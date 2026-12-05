import { readFileSync } from "node:fs";
import { join } from "node:path";
import { beforeEach, describe, expect, it } from "vitest";

// The page script of the `browser read` action (src-tauri/src/browser/js/read_markdown.js).
const script = readFileSync(join(process.cwd(), "src-tauri/src/browser/js/read_markdown.js"), "utf8");
const read = (html: string): string => {
	document.body.innerHTML = html;
	return new Function(`return ${script}`)() as string;
};

describe("browser read markdown", () => {
	beforeEach(() => {
		document.body.innerHTML = "";
	});

	// Catches: headings/links flattened to plain text, which loses the structure the agent reads for.
	it("keeps headings, links and emphasis", () => {
		const md = read('<h2>Cart</h2><p>Pay <a href="/pay">now</a>, <strong>fast</strong>.</p>');
		expect(md).toBe("## Cart\n\nPay [now](/pay), **fast**.");
	});

	// Catches: nested lists collapsing into one level.
	it("indents nested lists", () => {
		const md = read("<ul><li>a<ul><li>b</li></ul></li><li>c</li></ul>");
		expect(md).toBe("- a\n  - b\n- c");
	});

	// Catches: hidden or script text leaking into what the agent reads (and prompt-injection surface).
	it("drops scripts, styles and hidden elements", () => {
		const md = read('<p>shown</p><script>alert(1)</script><style>p{}</style><p style="display:none">secret</p>');
		expect(md).toBe("shown");
	});

	it("renders a table with a header rule", () => {
		const md = read("<table><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr></table>");
		expect(md).toBe("| A | B |\n| --- | --- |\n| 1 | 2 |");
	});
});
