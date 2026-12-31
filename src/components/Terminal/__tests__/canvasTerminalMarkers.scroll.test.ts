import { expect, it } from "vitest";
import { cachedMarkerSnapshot, createCanvasMarkerPlanner } from "../canvasTerminalMarkers";
import { createCanvasScrollController } from "../canvasTerminalScroll";
import { ATTR_DEFAULT_BG, ATTR_DEFAULT_FG, type DecodedRow, rowText } from "../canvasTerminalUtils";
import { paintOverlayBlocks } from "../suggestOverlay";
import { ViewportProjection } from "../viewportProjection";
import { metrics, painter } from "./gridPaintTestUtils";

function row(index: number, text: string): DecodedRow {
	const cells = Array.from(text).flatMap((c) => (c === "💬" ? [c.codePointAt(0)!, 0] : [c.codePointAt(0)!]));
	return {
		index,
		count: cells.length,
		wrapped: false,
		codepoints: Uint32Array.from(cells),
		fg: new Uint32Array(cells.length),
		bg: new Uint32Array(cells.length),
		attrs: new Uint8Array(cells.length).fill(ATTR_DEFAULT_BG | ATTR_DEFAULT_FG),
	};
}

// Catches: the first wheel frame discards a resolved marker plan with the row-cache generation.
it("keeps painted answer cells fixed through gesture entry, overscan, settle and backend return", () => {
	const history = new Map<number, DecodedRow>();
	for (let i = 0; i < 105; i++)
		history.set(
			i,
			row(i, i === 0 ? "❯ question" : i < 94 ? "  prompt context" : i === 94 ? "⏺ 💬 Answer" : "  continuation"),
		);
	const scroll = createCanvasScrollController();
	scroll.cacheRows(Array.from(history, ([abs, value]) => ({ abs, row: value })));
	const live = new Map(Array.from({ length: 8 }, (_, i) => [i, history.get(90 + i)!]));
	const gesture = (delta: number) => {
		if (scroll.position === null)
			scroll.beginGesture(
				Array.from(live, ([index, value]) => ({ abs: 90 + index, row: value })),
				90,
				8,
			);
		scroll.applyDelta(delta, 0, 90);
	};
	const planner = createCanvasMarkerPlanner();
	const snapshot = cachedMarkerSnapshot(rowText);
	const paint = painter();
	function frame(name: string, base: number, backend = false) {
		const get = (i: number) => (backend && i >= 0 && i < 8 ? history.get(base + i) : scroll.rowCache.get(base + i));
		const plan = planner(
			8,
			(i) => {
				const value = get(i);
				return value ? snapshot(value, get(i - 1)?.wrapped ?? false) : null;
			},
			[-base],
			undefined,
			{ base, generation: scroll.cacheGeneration },
		);
		const rows = new Map(
			Array.from({ length: 10 }, (_, n) => n - 1).flatMap((i) => {
				const value = get(i);
				return value ? [[i, { ...value, index: i }] as const] : [];
			}),
		);
		const projection = new ViewportProjection(rows, plan.hidden, plan.answerMarkers);
		paint.fillText.mockClear();
		const answer = rows.get(94 - base)!;
		const projected = projection.projectRow(answer)!;
		paint.renderer.paintRow(projected, 0, metrics);
		const cells = paint.textAt(metrics.baseline);
		const gutter = plan.blocks.some((block) => block.kind === "answer" && block.row === 94 - base);
		return { frame: name, cells, gutter };
	}
	const observed = [frame("rest", 90, true)];
	gesture(-0.25);
	observed.push(frame("fraction", 90));
	gesture(-0.75);
	observed.push(frame("one row", 89));
	scroll.snap();
	observed.push(frame("settle", 89));
	scroll.cacheRows(Array.from(history, ([abs, value]) => ({ abs, row: value })));
	observed.push(frame("backend return", 89, true));
	history.set(98, row(98, "  new output"));
	scroll.cacheRows([{ abs: 98, row: history.get(98)! }]);
	scroll.followHistory(1, 91, 1);
	observed.push(frame("new output during scroll", 89));
	expect(observed).toEqual(
		["rest", "fraction", "one row", "settle", "backend return", "new output during scroll"].map((frame) => ({
			frame,
			cells: "⏺ Answer",
			gutter: true,
		})),
	);
});

// Catches: retained classifications outlive edited context, a wrap change, reflow or history replacement.
it("invalidates an answer's context but keeps unchanged absolute rows across paint sources", () => {
	const planner = createCanvasMarkerPlanner();
	let rows = ["⏺ 💬 Answer", "  continuation", "⏺ tool output"].map((text) => ({ text, isWrapped: false }));
	const plan = (generation = 0) => planner(3, (i) => rows[i] ?? null, [], undefined, { base: 20, generation });
	expect([...plan().answerMarkers]).toEqual([0]);
	rows = rows.map((value) => ({ ...value })); // A backend frame has fresh decoded objects, not new content.
	expect([...plan().answerMarkers]).toEqual([0]);
	rows[0] = { text: "⏺ tool output", isWrapped: false };
	expect([...plan().answerMarkers]).toEqual([]);
	rows[0] = { text: "  💬 Answer", isWrapped: true };
	expect([...plan().answerMarkers]).toEqual([]);
	rows[0] = { text: "⏺ 💬 Answer", isWrapped: false };
	expect([...plan().answerMarkers]).toEqual([0]);
	rows[1] = { text: "❯ new prompt", isWrapped: false };
	expect(
		plan()
			.blocks.filter((block) => block.kind === "answer")
			.map((block) => block.row),
	).toEqual([0]);
	rows = [{ text: "❯ 💬 quoted prompt", isWrapped: false }];
	expect([...plan(1).answerMarkers]).toEqual([]);
});

// Catches: the same marker is omitted in the viewport but painted raw in either overscan slot.
it("keeps marker-cell omission when an absolute row crosses bottom and top overscan", () => {
	const planner = createCanvasMarkerPlanner();
	const history = new Map(Array.from({ length: 20 }, (_, i) => [i, row(i, i === 8 ? "⏺ 💬 Answer" : "plain text")]));
	const paint = painter();
	const outputs = [];
	for (const base of [0, 1, 8, 9]) {
		const plan = planner(
			8,
			(i) => {
				const value = history.get(base + i);
				return value ? { text: rowText(value), isWrapped: false } : null;
			},
			[],
			undefined,
			{ base, generation: 1 },
		);
		const index = 8 - base;
		const value = { ...history.get(8)!, index };
		const projection = new ViewportProjection(new Map([[index, value]]), plan.hidden, plan.answerMarkers);
		paint.fillText.mockClear();
		paint.renderer.paintRow(projection.projectRow(value)!, 0, metrics);
		outputs.push(paint.textAt(metrics.baseline));
	}
	expect(outputs).toEqual(["⏺ Answer", "⏺ Answer", "⏺ Answer", "⏺ Answer"]);
});

// Catches: a later prompt's scan overwrites an earlier answer's lookback row as unmarked.
it("keeps an earlier answer marked when scrolling back above a later prompt", () => {
	const planner = createCanvasMarkerPlanner();
	const history = new Map(
		Array.from({ length: 220 }, (_, i) => [
			i,
			row(
				i,
				i === 95
					? "⏺ 💬 Earlier answer"
					: i === 100
						? "❯ next question"
						: i === 101
							? "  context"
							: i === 102
								? "⏺ tool output"
								: "plain text",
			),
		]),
	);
	const snapshot = cachedMarkerSnapshot(rowText);
	const paint = painter();
	function planAt(base: number) {
		return planner(
			40,
			(i) => {
				const value = history.get(base + i);
				return value ? snapshot(value, false) : null;
			},
			[100 - base],
			undefined,
			{ base, generation: 1 },
		);
	}
	function paintAnswer() {
		const markers = planAt(90);
		const answer = { ...history.get(95)!, index: 5 };
		const projection = new ViewportProjection(new Map([[5, answer]]), markers.hidden, markers.answerMarkers);
		paint.fillText.mockClear();
		paint.renderer.paintRow(projection.projectRow(answer)!, 0, metrics);
		return {
			cells: paint.textAt(metrics.baseline),
			gutter: markers.blocks.some((block) => block.kind === "answer" && block.row === 5),
		};
	}
	const before = paintAnswer();
	planAt(160);
	const after = paintAnswer();
	expect([before, after]).toEqual(Array(2).fill({ cells: "⏺ Earlier answer", gutter: true }));
});

// Catches: a bottom-truncated answer gap remains unmarked after a viewport round trip.
it("replans bottom context when returning to the complete answer", () => {
	const planner = createCanvasMarkerPlanner();
	const history = new Map(
		Array.from({ length: 40 }, (_, i) => [
			i,
			row(
				i,
				i === 10
					? "⏺ 💬 First"
					: i === 11 || i === 15
						? "  continuation"
						: i === 12 || i === 14
							? ""
							: i === 13
								? "  Heading"
								: i === 16
									? "⏺ 💬 Second"
									: "plain text",
			),
		]),
	);
	const snapshot = cachedMarkerSnapshot(rowText);
	const paint = painter();
	const overlay = document.createElement("div");
	const observed = [10, 5, 10].map((base) => {
		const markers = planner(
			8,
			(i) => {
				const value = history.get(base + i);
				return value ? snapshot(value, false) : null;
			},
			[],
			undefined,
			{ base, generation: 1 },
		);
		const index = 12 - base;
		const gap = { ...history.get(12)!, index };
		const projection = new ViewportProjection(new Map([[index, gap]]), markers.hidden, markers.answerMarkers);
		paint.fillText.mockClear();
		paint.renderer.paintRow(projection.projectRow(gap)!, 0, metrics);
		paintOverlayBlocks(overlay, markers.blocks, metrics.cellHeight);
		return {
			cells: paint.textAt(metrics.baseline),
			gutter: [...overlay.children].some((element) => {
				const style = (element as HTMLElement).style;
				return style.top === `${index * metrics.cellHeight}px` && style.boxShadow !== "";
			}),
		};
	});
	expect(observed).toEqual([
		{ cells: "", gutter: true },
		{ cells: "", gutter: false },
		{ cells: "", gutter: true },
	]);
});

// Catches: a changed tail invalidates every row while the prompt prefix is unavailable.
it("keeps unchanged painted answer cells while ownership is pending and its tail changes", () => {
	const planner = createCanvasMarkerPlanner();
	const history = new Map(
		Array.from({ length: 13 }, (_, i) => [30 + i, row(30 + i, i === 4 ? "⏺ 💬 Answer" : "  continuation")]),
	);
	const snapshot = cachedMarkerSnapshot(rowText);
	const paint = painter();
	function frame(base: number) {
		const markers = planner(
			8,
			(i) => {
				const value = history.get(base + i);
				return value ? snapshot(value, false) : null;
			},
			[-base],
			undefined,
			{ base, generation: 1 },
		);
		const index = 34 - base;
		const answer = { ...history.get(34)!, index };
		const projection = new ViewportProjection(new Map([[index, answer]]), markers.hidden, markers.answerMarkers);
		paint.fillText.mockClear();
		paint.renderer.paintRow(projection.projectRow(answer)!, 0, metrics);
		return {
			cells: paint.textAt(metrics.baseline),
			gutter: markers.blocks.some((block) => block.kind === "answer" && block.row === index),
		};
	}
	const before = frame(30);
	history.set(35, row(35, "  changed streaming tail"));
	const pending = frame(34);
	expect([before, pending]).toEqual(Array(2).fill({ cells: "⏺ Answer", gutter: true }));
});

// Catches: retained marker context resurrects a row deliberately dropped as stale.
it("does not paint retained answer decoration for a committed cache miss", () => {
	const scroll = createCanvasScrollController();
	const planner = createCanvasMarkerPlanner();
	const snapshot = cachedMarkerSnapshot(rowText);
	scroll.cacheRows([
		{ abs: 1, row: row(1, "⏺ 💬 stale answer") },
		{ abs: 2, row: row(2, "⏺ tool output") },
	]);
	const overlay = document.createElement("div");
	function paintedGutters() {
		const markers = planner(
			3,
			(i) => {
				const value = scroll.rowCache.get(i);
				return value ? snapshot(value, false) : null;
			},
			[],
			undefined,
			{ base: 0, generation: scroll.cacheGeneration },
		);
		paintOverlayBlocks(overlay, markers.blocks, metrics.cellHeight);
		return [...overlay.children].map((element) => (element as HTMLElement).style.top);
	}
	expect(paintedGutters()).toEqual(["20px"]);
	scroll.commitLiveRows(1, 2);
	expect(paintedGutters()).toEqual([]);
});

// Catches: a new gesture preserves stale offscreen live rows or accepts their in-flight fetch.
it("refreshes the live cache band at gesture entry without dropping history", () => {
	const scroll = createCanvasScrollController();
	const prefix = row(50, "❯ retained prompt");
	scroll.cacheRows([
		{ abs: 50, row: prefix },
		{ abs: 100, row: row(100, "stale live") },
		{ abs: 101, row: row(101, "stale tail") },
	]);
	const startedAt = scroll.liveEpoch;
	const generation = scroll.cacheGeneration;
	scroll.beginGesture(
		[
			{ abs: 96, row: row(96, "current history") },
			{ abs: 97, row: row(97, "current viewport") },
		],
		100,
		8,
	);
	expect([...scroll.rowCache.keys()].sort((a, b) => a - b)).toEqual([50, 96, 97]);
	expect(scroll.rowCache.get(50)).toBe(prefix);
	expect(scroll.cacheGeneration).toBe(generation);
	const accepted = scroll.cacheFetchedRows(
		[
			{ abs: 99, row: row(99, "fetched history") },
			{ abs: 100, row: row(100, "stale in flight") },
		],
		startedAt,
		100,
	);
	expect({ accepted, rows: [...scroll.rowCache.keys()].sort((a, b) => a - b) }).toEqual({
		accepted: false,
		rows: [50, 96, 97, 99],
	});
});
