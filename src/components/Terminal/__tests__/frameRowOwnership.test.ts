import { describe, expect, it } from "vitest";
import { cachedMarkerSnapshot } from "../canvasTerminalMarkers";
import { createCanvasScrollController } from "../canvasTerminalScroll";
import type { DecodedFrame, DecodedRow, RowTextLayout } from "../canvasTerminalUtils";
import * as wire from "../canvasTerminalUtils";
import { FrameWorkloadRecorder } from "../frameWorkload";
import { ViewportProjection } from "../viewportProjection";

import { frameBytes, measureStorage } from "./frameAllocationProbe";

function install(rows: Map<number, DecodedRow>, frame: DecodedFrame) {
	const decision = wire.decideFrameGrid(
		{
			lastScreenRows: frame.screenRows,
			lastScreenCols: frame.screenCols,
			lastDisplayOffset: 0,
			lastHistorySize: 0,
			lastHistoryBase: 0,
			lastAltScreen: false,
			awaitingFullFrame: false,
		},
		frame,
		frame.screenRows,
	);
	expect(wire.installFrameRows(rows, frame, decision)).toBe(true);
}

// The fallback lets this same workload exercise the pre-ownership decoder: it
// must fail on allocation count, not merely on a missing new factory export.
function decoder(readers: () => Iterable<DecodedRow>) {
	return wire.createFrameDecoder?.(readers) ?? wire.decodeBinaryFrame;
}

// N2: the Rust grid payload / frontend decode-and-install seam.
describe("decoded frame row ownership", () => {
	it("creates zero cell-storage bytes per steady 38x132 frame after warm-up", () => {
		const rows = new Map<number, DecodedRow>();
		const decode = decoder(() => rows.values());
		const payload = frameBytes(Array.from({ length: 38 }, () => "x".repeat(132)));
		// The standalone path is a positive control for the allocation counter.
		expect(measureStorage(() => wire.decodeBinaryFrame(payload)).allocations).toEqual({
			storageBytes: 65208,
			backingStores: 152,
			typedArrays: 152,
			dataViews: 1,
		});
		const knownStorage = new WeakSet<ArrayBufferLike>();
		const newOutputStorageBytes = (frame: DecodedFrame) => {
			let bytes = 0;
			for (const row of frame.rows) {
				for (const cells of [row.codepoints, row.fg, row.bg, row.attrs]) {
					if (knownStorage.has(cells.buffer)) continue;
					knownStorage.add(cells.buffer);
					bytes += cells.buffer.byteLength;
				}
			}
			return bytes;
		};
		for (let frame = 0; frame < 2; frame++) {
			const decoded = decode(payload, rows)!;
			newOutputStorageBytes(decoded);
			install(rows, decoded);
		}
		const allocations = [];
		const outputStorageBytes = [];
		const objects = { rows: 0, frames: 0, rowArrays: 0 };
		const seen = new WeakSet<object>();
		const observe = (object: object, kind: keyof typeof objects) => {
			if (!seen.has(object)) objects[kind]++;
			seen.add(object);
		};
		for (let frame = 0; frame < 32; frame++) {
			const measured = measureStorage(() => decode(payload, rows)!);
			allocations.push(measured.allocations);
			// Also catch new output stores from built-ins such as TypedArray.slice,
			// which allocate internally without calling a global constructor.
			outputStorageBytes.push(newOutputStorageBytes(measured.value));
			observe(measured.value, "frames");
			observe(measured.value.rows, "rowArrays");
			for (const row of measured.value.rows) observe(row, "rows");
			install(rows, measured.value);
		}
		expect(allocations).toEqual(Array(32).fill({ storageBytes: 0, backingStores: 0, typedArrays: 0, dataViews: 1 }));
		expect(outputStorageBytes).toEqual(Array(32).fill(0));
		expect(objects).toEqual({ rows: 1216, frames: 32, rowArrays: 32 });
		expect([...rows.values()].map(wire.rowText)).toEqual(Array(38).fill("x".repeat(132)));
	});

	it("keeps retained and projected readers immutable while released storage is reused", () => {
		const rows = new Map<number, DecodedRow>();
		const history = createCanvasScrollController();
		const selectionRead = new Map<number, DecodedRow>();
		let painted: DecodedRow[] = [];
		const decode = decoder(function* () {
			yield* rows.values();
			yield* history.rowCache.values();
			yield* selectionRead.values();
			yield* painted;
		});
		install(rows, decode(frameBytes(["old one", "old two"]), rows)!);
		const recording = new FrameWorkloadRecorder();
		recording.paint(
			"terminal",
			rows,
			{
				metrics: {
					cellWidth: 10,
					cellHeight: 20,
					baseline: 15,
					fontSize: 14,
					dpr: 1,
					scaledCellWidth: 10,
					scaledCellHeight: 20,
				},
				fontFamily: "monospace",
				fontWeight: 400,
				width: 70,
				height: 40,
				background: "#000000",
				foreground: "#ffffff",
				neutral: "#000000",
				hidden: false,
				fullRepaint: true,
				projectionChanged: false,
				hiddenRows: [],
				answerMarkers: [],
			},
			0,
		);
		const frozenRecording = recording.freezeSnapshot("ownership");
		recording.clear();
		history.cacheRows([{ abs: 10, row: rows.get(0)! }]);
		selectionRead.set(11, rows.get(1)!);
		// Projection may change object identity while borrowing all four arrays.
		painted = [new ViewportProjection(rows, new Set([0])).projectRow(rows.get(1)!)!];
		const snapshot = cachedMarkerSnapshot(
			(layout: RowTextLayout) => layout.text,
			(layout, end) => wire.textLayoutSpanToCellRange(layout, 0, end)[1],
		)(wire.rowTextLayout(rows.get(1)!), false);
		for (let frame = 0; frame < 24; frame++) {
			install(rows, decode(frameBytes(["new one", "new two"]), rows)!);
		}
		expect(wire.rowText(history.rowCache.get(10)!)).toBe("old one");
		expect(wire.cellText(selectionRead.get(11)!, 0)).toBe("o");
		expect([...painted[0].codepoints]).toEqual([111, 108, 100, 32, 116, 119, 111]);
		expect([...painted[0].fg]).toEqual([1114112, 1114112, 1114112, 1114112, 1114112, 1114112, 1114112]);
		expect([...painted[0].bg]).toEqual([2228224, 2228224, 2228224, 2228224, 2228224, 2228224, 2228224]);
		expect([...painted[0].attrs]).toEqual([3, 3, 3, 3, 3, 3, 3]);
		history.clearCache();
		selectionRead.clear();
		painted = [];
		for (let frame = 0; frame < 4; frame++) install(rows, decode(frameBytes(["end one", "end two"]), rows)!);
		// A marker's lazy column callback owns its layout, not a recycled row.
		expect([snapshot.text, snapshot.endColumn!(7)]).toEqual(["old two", 7]);
		// Frozen evidence is an independent reader even after its live queue clears.
		const event = frozenRecording().events[0] as { rows: { codepoints: string }[] };
		expect(event.rows[1].codepoints).toBe("bwAAAGwAAABkAAAAIAAAAHQAAAB3AAAAbwAAAA==");
		expect([...rows.values()].map(wire.rowText)).toEqual(["end one", "end two"]);
	});
});
