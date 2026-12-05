import { render, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { VisibleIntersectionObserver } from "../helpers/visibleIntersectionObserver";

/**
 * The font/theme effect must re-run a full remeasure only when font or theme
 * change. Remeasure reads focus and block signals while it paints, so run
 * tracked it re-measured the pane (canvas reset, resize check) on every focus change.
 */

const { invoke, frameSink } = vi.hoisted(() => ({
	invoke: vi.fn(),
	frameSink: { current: null as ((data: ArrayBuffer) => void) | null },
}));

vi.mock("../../components/Terminal/canvasTerminalTransport", async (importOriginal) => ({
	...(await importOriginal<typeof import("../../components/Terminal/canvasTerminalTransport")>()),
	createTransport: () => ({
		onEvent: vi.fn().mockResolvedValue(undefined),
		subscribe: vi.fn(async (onFrame: (data: ArrayBuffer) => void) => {
			frameSink.current = onFrame;
		}),
		resubscribe: vi.fn().mockResolvedValue(undefined),
		unsubscribe: vi.fn(),
		ackFrame: vi.fn(),
		invoke,
	}),
}));
vi.mock("../../components/Terminal/gridRenderer", () => ({
	createGridRenderer: () => ({ setTheme: vi.fn(), invalidateCaches: vi.fn(), paintGrid: vi.fn(), paintRow: vi.fn() }),
}));

import CanvasTerminal from "../../components/Terminal/CanvasTerminal";
import { settingsStore } from "../../stores/settings";

const ROWS = 2;
const COLS = 30;
const HEADER_SIZE = 26;
const CELL_SIZE = 11;
const CELL_W = 8;

function frame(): ArrayBuffer {
	const buffer = new ArrayBuffer(HEADER_SIZE + ROWS * (4 + COLS * CELL_SIZE));
	const view = new DataView(buffer);
	view.setUint16(0, ROWS, true);
	view.setUint8(6, 1);
	view.setUint8(17, (2 << 3) | 0x20); // button-event tracking, SGR
	view.setUint16(18, ROWS, true);
	view.setUint16(20, COLS, true);
	let offset = HEADER_SIZE;
	for (let r = 0; r < ROWS; r++) {
		view.setUint16(offset, r, true);
		view.setUint16(offset + 2, COLS, true);
		offset += 4;
		for (let c = 0; c < COLS; c++) {
			view.setUint32(offset, " ".codePointAt(0) ?? 0, true);
			offset += CELL_SIZE;
		}
	}
	return buffer;
}

const scaleCalls = vi.hoisted(() => ({ count: 0 }));

describe("CanvasTerminal font/theme effect tracking", () => {
	let unmount: () => void;
	let keyInput: Element;

	beforeEach(async () => {
		scaleCalls.count = 0;
		invoke.mockReset().mockResolvedValue(null);
		frameSink.current = null;
		Object.defineProperty(document, "fonts", {
			configurable: true,
			value: { load: () => Promise.resolve([]), ready: Promise.resolve() },
		});
		const fns = new Map<string | symbol, unknown>();
		vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(
			new Proxy(
				{},
				{
					get: (_t, prop) => {
						if (prop === "measureText")
							return () => ({ width: CELL_W, fontBoundingBoxAscent: 10, fontBoundingBoxDescent: 3 });
						if (prop === "scale") return () => scaleCalls.count++;
						if (!fns.has(prop)) fns.set(prop, vi.fn());
						return fns.get(prop);
					},
				},
			) as unknown as CanvasRenderingContext2D,
		);
		vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue({
			width: 800,
			height: 1000,
			top: 0,
			left: 0,
			right: 800,
			bottom: 1000,
			x: 0,
			y: 0,
			toJSON: () => ({}),
		});
		vi.stubGlobal(
			"ResizeObserver",
			class {
				observe() {}
				disconnect() {}
			},
		);
		vi.stubGlobal("IntersectionObserver", VisibleIntersectionObserver);
		const view = render(() => <CanvasTerminal sessionId="remeasure-1" terminalId="remeasure-1" />);
		unmount = view.unmount;
		await waitFor(() => expect(frameSink.current).not.toBeNull());
		(frameSink.current as ((data: ArrayBuffer) => void) | null)?.(frame());
		const found = view.container.querySelector("input, textarea");
		if (!found) throw new Error("terminal input not mounted");
		keyInput = found;
		await new Promise((r) => setTimeout(r, 50));
	});

	afterEach(() => {
		unmount();
		vi.restoreAllMocks();
		vi.unstubAllGlobals();
	});

	// Catches: the font/theme effect tracking remeasure()'s reads, so each focus change re-measures the pane.
	it("does not re-measure the pane when focus changes", async () => {
		// A font change re-runs the effect now that a frame exists: that run is the one
		// whose tracked reads decide what re-triggers it.
		settingsStore.setFontWeight(settingsStore.state.fontWeight === 700 ? 400 : 700);
		await new Promise((r) => setTimeout(r, 50));
		const before = scaleCalls.count;
		expect(before).toBeGreaterThan(0);
		keyInput.dispatchEvent(new FocusEvent("focus"));
		await new Promise((r) => setTimeout(r, 50));
		keyInput.dispatchEvent(new FocusEvent("blur"));
		await new Promise((r) => setTimeout(r, 50));
		expect(scaleCalls.count).toBe(before);
	});
});
