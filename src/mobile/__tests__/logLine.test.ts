import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import {
	groupLineBlocks,
	hasBoxDrawing,
	type LogColor,
	type LogLine,
	lineMatchesNeedle,
	lineText,
	logColorToCss,
	normalizeLogLine,
	reflowDisplayLines,
	sameLine,
	spanStyle,
} from "../utils/logLine";

// --- logColorToCss ---

describe("logColorToCss", () => {
	it("returns undefined for undefined input", () => {
		expect(logColorToCss(undefined)).toBeUndefined();
	});

	it("returns undefined for empty object", () => {
		expect(logColorToCss({} as LogColor)).toBeUndefined();
	});

	it("maps rgb color to CSS rgb()", () => {
		expect(logColorToCss({ rgb: [255, 128, 0] })).toBe("rgb(255,128,0)");
	});

	it("maps ANSI 16-color index 0 (black) to CSS variable", () => {
		expect(logColorToCss({ idx: 0 })).toBe("var(--ansi-black)");
	});

	it("maps ANSI 16-color index 1 (red) to CSS variable", () => {
		expect(logColorToCss({ idx: 1 })).toBe("var(--ansi-red)");
	});

	it("maps ANSI 16-color index 15 (bright white) to CSS variable", () => {
		expect(logColorToCss({ idx: 15 })).toBe("var(--ansi-bright-white)");
	});

	it("maps ANSI 256-color cube index 16 to hex", () => {
		// idx 16 = cube(0,0,0) = #000000
		expect(logColorToCss({ idx: 16 })).toBe("#000000");
	});

	it("maps ANSI 256-color cube index 196 to red hex", () => {
		// idx 196 = cube(5,0,0) => r=255, g=0, b=0
		expect(logColorToCss({ idx: 196 })).toBe("#ff0000");
	});

	it("maps ANSI 256-color grayscale index 232 to dark gray", () => {
		// idx 232 = gray(0) = 8 => #080808
		expect(logColorToCss({ idx: 232 })).toBe("#080808");
	});

	it("maps ANSI 256-color grayscale index 255 to near-white", () => {
		// idx 255 = gray(23) = 8 + 23*10 = 238 => #eeeeee
		expect(logColorToCss({ idx: 255 })).toBe("#eeeeee");
	});

	it("prefers rgb over idx when both present", () => {
		expect(logColorToCss({ rgb: [1, 2, 3], idx: 5 })).toBe("rgb(1,2,3)");
	});
});

// --- spanStyle ---

describe("spanStyle", () => {
	it("returns undefined for plain text span", () => {
		expect(spanStyle({ text: "hello" })).toBeUndefined();
	});

	it("returns color for fg", () => {
		const result = spanStyle({ text: "x", fg: { idx: 1 } });
		expect(result).toEqual({ color: "var(--ansi-red)" });
	});

	it("returns background-color for bg", () => {
		const result = spanStyle({ text: "x", bg: { idx: 2 } });
		expect(result).toEqual({ "background-color": "var(--ansi-green)" });
	});

	it("returns font-weight for bold", () => {
		const result = spanStyle({ text: "x", bold: true });
		expect(result).toEqual({ "font-weight": "600" });
	});

	it("returns font-style for italic", () => {
		const result = spanStyle({ text: "x", italic: true });
		expect(result).toEqual({ "font-style": "italic" });
	});

	it("returns text-decoration for underline", () => {
		const result = spanStyle({ text: "x", underline: true });
		expect(result).toEqual({ "text-decoration": "underline" });
	});

	it("combines multiple attributes", () => {
		const result = spanStyle({
			text: "x",
			fg: { rgb: [255, 0, 0] },
			bold: true,
			underline: true,
		});
		expect(result).toEqual({
			color: "rgb(255,0,0)",
			"font-weight": "600",
			"text-decoration": "underline",
		});
	});
});

// --- normalizeLogLine ---

describe("normalizeLogLine", () => {
	it("wraps plain string into single span", () => {
		const result = normalizeLogLine("hello world");
		expect(result).toEqual({ spans: [{ text: "hello world" }] });
	});

	it("passes through valid LogLine object", () => {
		const logLine: LogLine = { spans: [{ text: "a", fg: { idx: 1 } }, { text: "b" }] };
		expect(normalizeLogLine(logLine)).toBe(logLine);
	});

	it("wraps number as string span", () => {
		expect(normalizeLogLine(42)).toEqual({ spans: [{ text: "42" }] });
	});

	it("wraps null as string span", () => {
		expect(normalizeLogLine(null)).toEqual({ spans: [{ text: "null" }] });
	});

	it("wraps undefined as string span", () => {
		expect(normalizeLogLine(undefined)).toEqual({ spans: [{ text: "undefined" }] });
	});
});

// --- normalizeLogLine: VS15 text presentation ---

describe("normalizeLogLine text presentation (VS15)", () => {
	const VS15 = "\uFE0E";

	it("appends VS15 after ● in plain string", () => {
		const result = normalizeLogLine("● Reading file...");
		expect(result.spans[0].text).toBe(`●${VS15} Reading file...`);
	});

	it("appends VS15 after ⏺ Ink bullet in LogLine span", () => {
		const line: LogLine = { spans: [{ text: "⏺ intent: do stuff" }] };
		const result = normalizeLogLine(line);
		expect(result.spans[0].text).toBe(`⏺${VS15} intent: do stuff`);
	});

	it("appends VS15 after Codex bullet • and ◦", () => {
		expect(normalizeLogLine("• Working (5s)").spans[0].text).toBe(`•${VS15} Working (5s)`);
		expect(normalizeLogLine("◦ Working (12s)").spans[0].text).toBe(`◦${VS15} Working (12s)`);
	});

	it("appends VS15 after Copilot ∴ thinking indicator", () => {
		expect(normalizeLogLine("∴ Thinking…").spans[0].text).toBe(`∴${VS15} Thinking…`);
	});

	it("appends VS15 after ⚙ gear and ✢ star", () => {
		expect(normalizeLogLine("⚙ Settings").spans[0].text).toBe(`⚙${VS15} Settings`);
		expect(normalizeLogLine("✢ Status line").spans[0].text).toBe(`✢${VS15} Status line`);
	});

	it("handles multiple emoji chars in one span", () => {
		const result = normalizeLogLine("● active ○ queued");
		expect(result.spans[0].text).toBe(`●${VS15} active ○${VS15} queued`);
	});

	it("does not modify plain text without emoji chars", () => {
		const result = normalizeLogLine("hello world");
		expect(result.spans[0].text).toBe("hello world");
	});

	it("applies VS15 across all spans in a LogLine", () => {
		const line: LogLine = {
			spans: [{ text: "● ", fg: { idx: 2 } }, { text: "⚙ config" }],
		};
		const result = normalizeLogLine(line);
		expect(result.spans[0].text).toBe(`●${VS15} `);
		expect(result.spans[1].text).toBe(`⚙${VS15} config`);
	});
});

// --- hasBoxDrawing ---

describe("hasBoxDrawing", () => {
	it("returns false for plain text", () => {
		expect(hasBoxDrawing({ spans: [{ text: "hello world" }] })).toBe(false);
	});

	it("returns false for empty line", () => {
		expect(hasBoxDrawing({ spans: [] })).toBe(false);
	});

	it("returns true for line with vertical bar │", () => {
		expect(hasBoxDrawing({ spans: [{ text: "│ col1 │ col2 │" }] })).toBe(true);
	});

	it("returns true for line with tree branch ├──", () => {
		expect(hasBoxDrawing({ spans: [{ text: "├── src/" }] })).toBe(true);
	});

	it("returns true for line with corner └", () => {
		expect(hasBoxDrawing({ spans: [{ text: "└── README.md" }] })).toBe(true);
	});

	it("returns true for horizontal rule ─", () => {
		expect(hasBoxDrawing({ spans: [{ text: "┌─────────┐" }] })).toBe(true);
	});

	it("detects box-drawing in any span", () => {
		expect(
			hasBoxDrawing({
				spans: [{ text: "prefix ", fg: { idx: 2 } }, { text: "│ data" }],
			}),
		).toBe(true);
	});

	it("returns false for ASCII pipe |", () => {
		expect(hasBoxDrawing({ spans: [{ text: "echo foo | grep bar" }] })).toBe(false);
	});

	it("returns false for ASCII dash -", () => {
		expect(hasBoxDrawing({ spans: [{ text: "--- separator ---" }] })).toBe(false);
	});
});

// --- groupLineBlocks ---

const text = (s: string): LogLine => ({ spans: [{ text: s }] });

describe("groupLineBlocks", () => {
	it("returns empty array for empty input", () => {
		expect(groupLineBlocks([])).toEqual([]);
	});

	it("wraps plain text lines as individual text blocks", () => {
		const lines = [text("hello"), text("world")];
		const blocks = groupLineBlocks(lines);
		expect(blocks).toEqual([
			{ type: "text", line: lines[0] },
			{ type: "text", line: lines[1] },
		]);
	});

	it("groups consecutive box-drawing lines into a single table block", () => {
		const lines = [text("┌───────┐"), text("│ data  │"), text("└───────┘")];
		const blocks = groupLineBlocks(lines);
		expect(blocks).toEqual([{ type: "table", lines }]);
	});

	it("interleaves text and table blocks", () => {
		const lines = [text("before"), text("┌───┐"), text("│ x │"), text("└───┘"), text("after")];
		const blocks = groupLineBlocks(lines);
		expect(blocks).toHaveLength(3);
		expect(blocks[0]).toEqual({ type: "text", line: lines[0] });
		expect(blocks[1]).toEqual({ type: "table", lines: [lines[1], lines[2], lines[3]] });
		expect(blocks[2]).toEqual({ type: "text", line: lines[4] });
	});

	// Catches: an agent's thinking gutter (Grok prints "┃ text") grouped into a
	// non-wrapping table that is cut at the right edge and blocks vertical scroll.
	it("keeps prose behind a leading vertical-bar gutter as text blocks", () => {
		const lines = [
			text("┃ Ho trovato un filtro protocollo attivo nel percorso /Users/stefano."),
			text("┃"),
			text("  ┃ Il filtro è in straus/.ego/anthropic-protocol-filter.py."),
			text("│ quoted reply line"),
		];
		const blocks = groupLineBlocks(lines);
		expect(blocks.map((b) => b.type)).toEqual(["text", "text", "text", "text"]);
	});

	// Catches: the gutter rule swallowing real tables whose rows also start with a bar.
	it("still groups bordered tables and trees whose rows start with a bar", () => {
		const lines = [text("┌─────┬─────┐"), text("│ a   │ b   │"), text("├─────┼─────┤"), text("│ ├── src │")];
		const blocks = groupLineBlocks(lines);
		expect(blocks).toEqual([{ type: "table", lines }]);
	});

	it("handles multiple separate table blocks", () => {
		const lines = [text("├── src/"), text("└── lib/"), text("gap"), text("│ col │")];
		const blocks = groupLineBlocks(lines);
		expect(blocks).toHaveLength(3);
		expect(blocks[0]).toEqual({ type: "table", lines: [lines[0], lines[1]] });
		expect(blocks[1]).toEqual({ type: "text", line: lines[2] });
		expect(blocks[2]).toEqual({ type: "table", lines: [lines[3]] });
	});
});

// --- Per-line derivation cache (F130 / F137) ---
//
// The mobile view re-derives blocks and filter text for the whole screen on
// every frame. Before the cache, `groupLineBlocks` handed Solid's
// reference-keyed `<For>` a brand-new wrapper for every line on every call, so
// no line ever matched its previous identity and the whole rendered DOM was
// rebuilt per frame. These tests pin the identity contract that makes reuse
// possible, and the "reads" counters prove the text is derived once per line
// rather than once per call.

describe("mobile prose reflow", () => {
	const row = (value: string, cols = 80): LogLine => ({ spans: [{ text: value }], cols });

	it("rejoins source-width prose so the mobile viewport wraps it once", () => {
		const lines = [
			row("  Il mio giudizio ragionato richiede ancora una misura prima di"),
			row("  trasformarlo in un dato."),
		];
		const result = reflowDisplayLines(lines);
		expect(result.map(lineText)).toEqual([
			"  Il mio giudizio ragionato richiede ancora una misura prima di trasformarlo in un dato.",
		]);
	});

	it("measures rows in code points, so emoji do not force a join", () => {
		const wide = `  ${"word ".repeat(15)}abc`; // 80 code points: the run's wrap width
		// 72 code points but 76 UTF-16 units: "hello" (5) would have fit after it
		// (72 + 1 + 5 <= 80), so the agent ended this row on purpose.
		const withEmoji = `  🚀🚀🚀🚀 ${"ab ".repeat(21)}xy`;
		expect([...withEmoji].length).toBe(72);
		const lines = [row(wide), row(withEmoji), row("  hello there")];
		expect(reflowDisplayLines(lines).map(lineText)).toEqual([`${wide} ${withEmoji.trimStart()}`, "  hello there"]);
	});

	it("rejoins Claude's 80-column prose inside a 220-column PTY", () => {
		const lines = [
			row("  Ho recuperato il piano originale e l'analisi completa su Roma, che erano andati", 220),
			row("  persi perché plans/ è in .gitignore.", 220),
		];
		expect(reflowDisplayLines(lines).map(lineText)).toEqual([
			"  Ho recuperato il piano originale e l'analisi completa su Roma, che erano andati persi perché plans/ è in .gitignore.",
		]);
	});

	it("keeps deliberate short lines and blank paragraph breaks", () => {
		const lines = [row("First short line"), row("Second short line"), row(""), row("Third line")];
		expect(reflowDisplayLines(lines).map(lineText)).toEqual(lines.map(lineText));
	});

	it("keeps list items and box drawing separate from prose", () => {
		const lines = [
			row("  A long paragraph near the terminal edge with enough words to fill"),
			row("  - a list item"),
			row("┌────┐"),
			row("│ x  │"),
		];
		expect(reflowDisplayLines(lines).map(lineText)).toEqual(lines.map(lineText));
	});

	describe("Claude tool bullet blink (1747-ea9e)", () => {
		// Claude repaints the leading ⏺ as a space while it pulses; the rows below
		// are byte-identical in both frames.
		const body = "Bash(cd ~/Gits/personal/orchestrator && B=~/Gits/.tmp/brief.md; printf x; the worktree is…)";
		const frame = (lead: string): LogLine[] => [
			row(`${lead} ${body}`, 120),
			row("  ⎿  Running… (1m 21s · timeout 5m)", 120),
			row("     (ctrl+b to run in background)", 120),
		];

		it("keeps the same rows whether the bullet is shown or blank", () => {
			const on = reflowDisplayLines(frame("⏺")).map(lineText);
			const off = reflowDisplayLines(frame(" ")).map(lineText);
			expect(off).toHaveLength(on.length);
			expect(off.map((t) => t.replace(/^[⏺ ]/, ""))).toEqual(on.map((t) => t.replace(/^[⏺ ]/, "")));
		});

		it("never folds a ⎿ result row into the tool row above", () => {
			for (const lead of ["⏺", " "]) {
				expect(reflowDisplayLines(frame(lead)).map(lineText)).toEqual(frame(lead).map(lineText));
			}
		});

		it("joins a wrapped continuation of a bulleted row identically in both frames", () => {
			const wrapped = (lead: string): LogLine[] => [
				row(`${lead} Il mio giudizio ragionato richiede ancora una misura prima di`, 120),
				row("  trasformarlo in un dato.", 120),
			];
			const on = reflowDisplayLines(wrapped("⏺")).map(lineText);
			const off = reflowDisplayLines(wrapped(" ")).map(lineText);
			expect(on).toHaveLength(1);
			expect(off).toHaveLength(1);
		});
	});

	it("reuses an unchanged joined line and keeps continuation styling", () => {
		const lines = [
			row("  Il mio giudizio ragionato richiede ancora una misura prima di"),
			{ spans: [{ text: "  trasformarlo", bold: true }], cols: 80 },
		];
		const first = reflowDisplayLines(lines);
		expect(reflowDisplayLines(lines)[0]).toBe(first[0]);
		expect(first[0].spans.at(-1)).toEqual({ text: "trasformarlo", bold: true });
	});
});

describe("line derivation cache", () => {
	/** A LogLine whose span text counts how often it is read. */
	function countingLine(text: string): { line: LogLine; reads: () => number } {
		let reads = 0;
		const line = {
			spans: [
				{
					get text() {
						reads++;
						return text;
					},
				},
			],
		} as unknown as LogLine;
		return { line, reads: () => reads };
	}

	it("returns the same block object for an unchanged line", () => {
		const line: LogLine = { spans: [{ text: "hello" }] };
		const first = groupLineBlocks([line]);
		const second = groupLineBlocks([line]);
		expect(second[0]).toBe(first[0]);
	});

	it("gives each line its own block", () => {
		const a: LogLine = { spans: [{ text: "a" }] };
		const b: LogLine = { spans: [{ text: "b" }] };
		const blocks = groupLineBlocks([a, b]);
		expect(blocks[0]).not.toBe(blocks[1]);
	});

	it("keeps a table block stable while its rows are unchanged", () => {
		const top: LogLine = { spans: [{ text: "┌─┐" }] };
		const bottom: LogLine = { spans: [{ text: "└─┘" }] };
		const first = groupLineBlocks([top, bottom]);
		const second = groupLineBlocks([top, bottom]);
		expect(first[0].type).toBe("table");
		expect(second[0]).toBe(first[0]);
	});

	it("rebuilds a table block when the group gains a row", () => {
		const top: LogLine = { spans: [{ text: "┌─┐" }] };
		const bottom: LogLine = { spans: [{ text: "└─┘" }] };
		const middle: LogLine = { spans: [{ text: "├─┤" }] };
		const first = groupLineBlocks([top, bottom]);
		const second = groupLineBlocks([top, middle, bottom]);
		expect(second[0]).not.toBe(first[0]);
		expect(second[0]).toEqual({ type: "table", lines: [top, middle, bottom] });
	});

	it("reads a line's text once however often it is filtered", () => {
		const { line, reads } = countingLine("Hello World");
		expect(lineMatchesNeedle(line, "hello")).toBe(true);
		expect(lineMatchesNeedle(line, "world")).toBe(true);
		expect(lineMatchesNeedle(line, "nope")).toBe(false);
		expect(reads()).toBe(1);
	});

	it("scans a line for box drawing once however often it is grouped", () => {
		const { line, reads } = countingLine("plain text");
		groupLineBlocks([line]);
		groupLineBlocks([line]);
		groupLineBlocks([line]);
		expect(reads()).toBe(1);
	});

	it("re-derives a line that normalizeLogLine rewrote in place", () => {
		const line: LogLine = { spans: [{ text: "● ready" }] };
		expect(lineText(line)).toBe("● ready");
		normalizeLogLine(line);
		expect(lineText(line)).toBe("●︎ ready");
	});
});

// Catches adding a space inside a word or stripping a real margin separator.
describe("softwrap_1977", () => {
	it("uses recorded terminal wrap boundaries without guessing whitespace", () => {
		for (const cols of [24, 64]) {
			const capture = readFileSync(`src-tauri/src/fixtures/agent_prompts/softwrap-spaces-1977-${cols}.tcap`);
			let raw = "";
			for (let offset = 13; offset < capture.length; ) {
				const length = capture.readUInt32LE(offset + 9);
				raw += capture.subarray(offset + 13, offset + 13 + length).toString();
				offset += 13 + length;
			}
			// These controlled ASCII recordings have no cursor controls or wide cells.
			const lines: LogLine[] = raw.split("\r\n").flatMap((logical) => {
				const rows: LogLine[] = [];
				for (let start = 0; start < logical.length; start += cols) {
					rows.push({
						spans: [{ text: logical.slice(start, start + cols) }],
						cols,
						wrapped: start + cols < logical.length,
					});
				}
				return rows;
			});
			expect(reflowDisplayLines(lines).map(lineText).join("\n")).toBe(raw.replaceAll("\r\n", "\n"));
		}
	});
	it("invalidates a retained screen row when only its wrap boundary changes", () => {
		const spans = [{ text: "same visible cells" }];
		expect(sameLine({ spans, cols: 64, wrapped: true }, { spans, cols: 64, wrapped: false })).toBe(false);
	});
	it("keeps explicit hard breaks even when the old prose heuristic would join", () => {
		const lines = [
			{ spans: [{ text: "a".repeat(64) }], cols: 64, wrapped: false },
			{ spans: [{ text: "second paragraph" }], cols: 64, wrapped: false },
		];
		expect(reflowDisplayLines(lines)).toEqual(lines);
	});
});
