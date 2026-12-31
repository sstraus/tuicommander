import { describe, expect, it } from "vitest";
import { parseChart } from "../../utils/chartBlock";

describe("parseChart", () => {
	// Catches: a parser that measures the bars instead of reading the numbers.
	it("reads a single-series block from the numbers, ignoring wrong bar lengths", () => {
		const body = [
			"Latency p95 (ms)",
			"claude-fable  ████████████████████  412",
			"gpt-sol       ██                    655",
			"gemini-ultra  ████████████████▍     538",
		].join("\n");
		expect(parseChart(body)).toEqual({
			title: "Latency p95 (ms)",
			kind: "bar",
			categories: ["claude-fable", "gpt-sol", "gemini-ultra"],
			series: [{ name: "", unit: "", values: [412, 655, 538] }],
		});
	});

	// Catches: header names lost or shifted when the header has no cell above the labels.
	it("reads a multi-series block with a header row", () => {
		const body = [
			"Build time (s)",
			"          before  after",
			"core         120     52",
			"web-ui        88     61",
			"plugins       43     40",
		].join("\n");
		expect(parseChart(body)).toEqual({
			title: "Build time (s)",
			kind: "bar",
			categories: ["core", "web-ui", "plugins"],
			series: [
				{ name: "before", unit: "", values: [120, 88, 43] },
				{ name: "after", unit: "", values: [52, 61, 40] },
			],
		});
	});

	// Catches: `chart line` read as items by series instead of series by points in time.
	it("reads a trend block as one series per row", () => {
		const body = [
			"Requests per minute",
			"      Mon  Tue  Wed  Thu  Fri",
			"api   120  135  160  210  190",
			"web    80   82   90   95  110",
		].join("\n");
		expect(parseChart(body, "chart line")).toEqual({
			title: "Requests per minute",
			kind: "line",
			categories: ["Mon", "Tue", "Wed", "Thu", "Fri"],
			series: [
				{ name: "api", unit: "", values: [120, 135, 160, 210, 190] },
				{ name: "web", unit: "", values: [80, 82, 90, 95, 110] },
			],
		});
	});

	// Catches: a zero drawn as a lone dot, thousands separators or units rejecting a valid block.
	it("accepts a zero marker, thousands commas and units", () => {
		const body = ["Cost", "alpha  ████  $1,200", "beta   ·     $0", "gamma  ██    $600"].join("\n");
		expect(parseChart(body)?.series).toEqual([{ name: "", unit: "$", values: [1200, 0, 600] }]);
	});

	// Catches: an invalid block drawn as a misleading chart instead of staying a code block.
	it.each([
		["prose only", "This is not a chart.\nJust two lines of text."],
		["one data row", "Title\nonly  ███  3"],
		["prose after the data", "T\na  ██  1\nb  ██  2\nsee above"],
		["rows of different widths", "T\na  1  2\nb  3"],
		["decimal comma", "T\na  ██  1,5\nb  ██  2,5"],
		["five series", "T\na  1  2  3  4  5\nb  1  2  3  4  5"],
		["header that does not fit the columns", "T\nx  y  z  w\na  1  2\nb  3  4"],
	])("returns null for %s", (_name, body) => {
		expect(parseChart(body)).toBeNull();
	});

	// Catches: an unknown chart kind (for example `chart pie`) drawn as bars.
	it("returns null for an unknown kind or a single-point trend", () => {
		expect(parseChart("T\na  ██  1\nb  ██  2", "chart pie")).toBeNull();
		expect(parseChart("T\na  1\nb  2", "chart line")).toBeNull();
	});
});
