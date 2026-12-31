import { CHART_BAR_RUNS, parseChart } from "../../utils/chartBlock";
import { ATTR_DEFAULT_BG, ATTR_INVERSE, type DecodedRow, rowText, utf16SpanToCellRange } from "./canvasTerminalUtils";
import type { ViewportProjection } from "./viewportProjection";

// Rows read beyond each viewport edge: a full chart (24 rows, the parser limit) plus the
// boundary row that establishes a run is complete, not a clipped chart.
export const CHART_LOOKAROUND = 25;
const MIN_PLOT_WIDTH = 4;
const BLOCK_GLYPH = /[▀-▟■]/;

export interface ChartBar {
	row: number;
	column: number;
	maskWidth: number;
	start: number;
	width: number;
	background: string;
}

interface BarRow {
	index: number;
	row: DecodedRow;
	text: string;
	block: boolean;
	indent: number;
	column: number;
	numberColumn: number;
	numberEnd: number;
	background: string;
}

/** Locate decoration only. The shared chart parser remains the authority for labels and numbers. */
function barRow(index: number, row: DecodedRow, background: string): BarRow | null {
	if (row.wrapped) return null;
	const text = rowText(row);
	const runs = [...text.matchAll(CHART_BAR_RUNS)];
	if (runs.length !== 1) return null;
	const run = runs[0];
	if (!text.slice(0, run.index).trim()) return null;
	const after = run.index + run[0].length;
	const gap = text.slice(after).search(/\S/);
	if (gap < 1) return null;
	const [column] = utf16SpanToCellRange(row, run.index, run.index);
	const [numberColumn] = utf16SpanToCellRange(row, after + gap, after + gap);
	const end = text.trimEnd().length;
	const [numberEnd] = utf16SpanToCellRange(row, end, end);
	// Do not paint over inverse video or a background boundary.
	const bg = row.attrs[column] & ATTR_DEFAULT_BG ? background : `#${row.bg[column].toString(16).padStart(6, "0")}`;
	for (let col = column; col < numberColumn; col++) {
		const cellBg = row.attrs[col] & ATTR_DEFAULT_BG ? background : `#${row.bg[col].toString(16).padStart(6, "0")}`;
		if (row.attrs[col] & ATTR_INVERSE || cellBg !== bg) return null;
	}
	return {
		index,
		row,
		text,
		block: BLOCK_GLYPH.test(run[0]),
		indent: text.search(/\S/),
		column,
		numberColumn,
		numberEnd,
		background: bg,
	};
}

/** Read-only paint plan for consecutive bar rows, including cached rows just outside the viewport.
 * CLIs erase fences, so numeric-only tables and isolated bars deliberately remain literal.
 */
export function planChartBars(
	first: number,
	end: number,
	getRow: (index: number) => DecodedRow | null,
	projection: ViewportProjection,
	background: string,
): ChartBar[] {
	const bars: ChartBar[] = [];
	let run: BarRow[] = [];
	const flush = () => {
		if (run.length < 2) {
			run = [];
			return;
		}
		const firstRow = run[0].index;
		const lastRow = run.at(-1)!.index;
		// Missing cache edges and wrapped fragments are not a complete chart.
		const before = getRow(firstRow - 1);
		const after = getRow(lastRow + 1);
		// `==`, `##` and lone dashes or dots alone are code or table text, not a chart.
		const startAligned = run.every((item) => item.numberColumn === run[0].numberColumn);
		const endAligned = run.every((item) => item.numberEnd === run[0].numberEnd);
		const plotWidth = Math.min(20, ...run.map((item) => item.numberColumn - item.column - 1));
		if (
			!before ||
			!after ||
			before.wrapped ||
			after.wrapped ||
			firstRow === first ||
			lastRow === end - 1 ||
			!run.some((item) => item.block) ||
			!(startAligned || endAligned) ||
			plotWidth < MIN_PLOT_WIDTH
		) {
			run = [];
			return;
		}
		const chart = parseChart(run.map((item) => item.text).join("\n"));
		if (chart?.kind === "bar" && chart.series.length === 1) {
			const values = chart.series[0].values;
			const min = Math.min(0, ...values);
			const max = Math.max(0, ...values);
			const span = max - min || 1;
			run.forEach((item, index) => {
				const row = projection.displayRow(item.index);
				if (row === null) return;
				const zero = (-min / span) * plotWidth;
				const value = (values[index] / span) * plotWidth;
				bars.push({
					row,
					column: projection.displayCol(item.index, item.column),
					maskWidth: item.numberColumn - item.column,
					start: zero + Math.min(0, value),
					width: Math.abs(value),
					background: item.background,
				});
			});
		}
		run = [];
	};
	for (let index = first; index < end; index++) {
		const row = getRow(index);
		const candidate = row && !getRow(index - 1)?.wrapped ? barRow(index, row, background) : null;
		if (!candidate || (run.length > 0 && (candidate.indent !== run[0].indent || candidate.column !== run[0].column)))
			flush();
		if (candidate) run.push(candidate);
	}
	flush();
	return bars;
}

/** A separate layer below selection/search, like the suggest overlay; no cells are replaced. */
export function paintChartBars(
	container: HTMLElement,
	bars: readonly ChartBar[],
	cellWidth: number,
	cellHeight: number,
): void {
	container.replaceChildren();
	for (const bar of bars) {
		const mask = document.createElement("div");
		mask.dataset.terminalChart = "bar";
		mask.style.cssText = `position:absolute;left:${bar.column * cellWidth}px;top:${bar.row * cellHeight}px;width:${bar.maskWidth * cellWidth}px;height:${cellHeight}px;background:${bar.background}`;
		const fill = document.createElement("div");
		fill.style.cssText = `position:absolute;left:${bar.start * cellWidth}px;top:20%;width:${bar.width * cellWidth}px;height:60%;background:var(--accent)`;
		mask.appendChild(fill);
		container.appendChild(mask);
	}
}
