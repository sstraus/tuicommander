/**
 * Text-first `chart` fenced blocks (story 3602-4c4b).
 *
 * The block body is already a readable chart: an optional title, an optional
 * header row, then `label  bar  number` rows. Only labels and numbers are read;
 * the bars are decoration, so a bar drawn too long or too short cannot change
 * the chart. Anything outside the grammar returns null and stays a code block.
 */

export interface ChartSeries {
	name: string;
	unit: string;
	values: number[];
}

export interface ChartData {
	title: string;
	kind: "bar" | "line";
	categories: string[];
	series: ChartSeries[];
}

// A bar run, or the lone dot or dash some models draw for a zero value.
export const CHART_BAR_RUNS = /[▀-▟■]+|(?<=\s)(?:[#=]{2,}|[·.–—-])(?=\s)/g;
const NUMBER = /^([$€£]?)(-?\d{1,3}(?:,\d{3})+(?:\.\d+)?|-?\d+(?:\.\d+)?)(\s?[%a-zA-Zµ°/]{0,8})$/;
const MAX_ROWS = 24;
const MAX_SERIES = 4;

function parseNumber(cell: string): { value: number; unit: string } | null {
	const match = NUMBER.exec(cell.trim());
	if (!match) return null;
	return { value: Number(match[2].replaceAll(",", "")), unit: (match[1] + match[3]).trim() };
}

/** Columns are separated by two or more spaces, so a label keeps its single spaces. A bar run counts as a separator. */
function cells(line: string): string[] {
	return line
		.replace(CHART_BAR_RUNS, "  ")
		.trim()
		.split(/\s{2,}/);
}

/** `info` is the fence info string: `chart` or `chart line`. */
export function parseChart(body: string, info = "chart"): ChartData | null {
	const words = info.trim().split(/\s+/);
	if (words[0] !== "chart" || words.length > 2 || (words[1] !== undefined && words[1] !== "line")) return null;
	const lines = body.split("\n").filter((line) => line.trim() !== "");
	if (lines.length < 2) return null;
	let title = "";
	let header: string[] | null = null;
	const rows: { label: string; numbers: { value: number; unit: string }[] }[] = [];
	for (const line of lines) {
		const parts = cells(line);
		const numbers = parts.slice(1).map(parseNumber);
		if (parts.length >= 2 && numbers.every((number) => number !== null)) {
			rows.push({ label: parts[0], numbers: numbers as { value: number; unit: string }[] });
		} else if (rows.length > 0)
			return null; // prose after data: not our grammar
		else if (parts.length === 1 && !title && !header) title = parts[0];
		else if (!header) header = parts;
		else return null;
	}
	const width = rows[0]?.numbers.length ?? 0;
	if (rows.length > MAX_ROWS || width < 1 || width > MAX_ROWS) return null;
	if (rows.some((row) => row.numbers.length !== width)) return null;
	// A header names the number columns; it may or may not carry a cell above the label column.
	if (header && header.length !== width && header.length !== width + 1) return null;
	const names = header ? header.slice(header.length - width) : [];
	if (words[1] === "line") {
		// A trend reads left to right: each row is one series, each column one point in time.
		if (width < 2 || rows.length > MAX_SERIES) return null;
		return {
			title,
			kind: "line",
			categories: Array.from({ length: width }, (_, index) => names[index] ?? `${index + 1}`),
			series: rows.map((row) => ({
				name: row.label,
				unit: row.numbers[0].unit,
				values: row.numbers.map((number) => number.value),
			})),
		};
	}
	if (rows.length < 2 || width > MAX_SERIES) return null;
	return {
		title,
		kind: "bar",
		categories: rows.map((row) => row.label),
		series: Array.from({ length: width }, (_, index) => ({
			name: names[index] ?? "",
			unit: rows[0].numbers[index].unit,
			values: rows.map((row) => row.numbers[index].value),
		})),
	};
}

const escapeXml = (text: string) =>
	text.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;").replaceAll('"', "&quot;");

// Literal names: the CSS purge step keeps only class names it finds in source.
const SERIES_CLASS = ["md-chart-s0", "md-chart-s1", "md-chart-s2", "md-chart-s3"];
const CHAR_W = 7; // approximate width of one 12px UI-font character
const PLOT_W = 360;

function legend(series: ChartSeries[], y: number): string {
	if (series.length < 2) return "";
	let x = 0;
	return series
		.map((s, index) => {
			const item = `<rect class="${SERIES_CLASS[index]}" x="${x}" y="${y - 9}" width="10" height="10" rx="2"/><text x="${x + 14}" y="${y}">${escapeXml(s.name)}</text>`;
			x += 28 + s.name.length * CHAR_W;
			return item;
		})
		.join("");
}

/** Horizontal bars (grouped for several series) or one polyline per series. Colours come from CSS classes. */
export function chartSvg(chart: ChartData): string {
	const parts: string[] = [];
	let top = 8;
	if (chart.title) {
		parts.push(`<text class="md-chart-title" x="0" y="16">${escapeXml(chart.title)}</text>`);
		top = 28;
	}
	if (chart.series.length > 1) {
		parts.push(legend(chart.series, top + 10));
		top += 22;
	}
	const values = chart.series.flatMap((s) => s.values);
	const max = Math.max(...values, 0) || 1;
	const min = Math.min(...values, 0);
	let left: number;
	let height: number;
	if (chart.kind === "line") {
		left = 16 + Math.max(...values.map((v) => String(v).length)) * CHAR_W;
		const plotH = 140;
		const span = max - min || 1;
		const yOf = (v: number) => top + plotH - ((v - min) / span) * plotH;
		const step = PLOT_W / Math.max(1, chart.categories.length - 1);
		parts.push(
			`<line class="md-chart-axis" x1="${left}" y1="${top + plotH}" x2="${left + PLOT_W}" y2="${top + plotH}"/>`,
		);
		for (const v of [min, max]) {
			parts.push(`<text x="${left - 6}" y="${yOf(v) + 4}" text-anchor="end">${v}</text>`);
		}
		chart.series.forEach((s, index) => {
			const points = s.values.map((v, i) => `${(left + i * step).toFixed(1)},${yOf(v).toFixed(1)}`).join(" ");
			parts.push(`<polyline class="md-chart-line ${SERIES_CLASS[index]}" points="${points}"/>`);
		});
		chart.categories.forEach((label, i) => {
			parts.push(
				`<text x="${(left + i * step).toFixed(1)}" y="${top + plotH + 16}" text-anchor="middle">${escapeXml(label)}</text>`,
			);
		});
		height = top + plotH + 24;
	} else {
		left = 12 + Math.min(24, Math.max(...chart.categories.map((label) => label.length))) * CHAR_W;
		const rowH = 22;
		const band = rowH * chart.series.length + 6;
		chart.categories.forEach((label, row) => {
			const y = top + row * band;
			parts.push(`<text x="${left - 8}" y="${y + 15}" text-anchor="end">${escapeXml(label)}</text>`);
			chart.series.forEach((s, index) => {
				const value = s.values[row];
				const w = Math.max(0, (value / max) * PLOT_W);
				const by = y + index * rowH;
				parts.push(
					`<rect class="${SERIES_CLASS[index]}" x="${left}" y="${by + 3}" width="${w.toFixed(1)}" height="${rowH - 6}" rx="2"/>`,
				);
				parts.push(`<text x="${(left + w + 6).toFixed(1)}" y="${by + 15}">${value}${escapeXml(s.unit)}</text>`);
			});
		});
		height = top + band * chart.categories.length;
	}
	const width = left + PLOT_W + 80;
	return `<svg class="md-chart" xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${width} ${height}" width="${width}" height="${height}" role="img" aria-label="${escapeXml(chart.title || "Chart")}">${parts.join("")}</svg>`;
}
