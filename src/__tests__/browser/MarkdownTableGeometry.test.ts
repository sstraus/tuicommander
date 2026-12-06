// @vitest-environment node
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { basename, join } from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";

// Reuses the Chrome/CDP harness of the chat wrap check with this page and these widths.
// Layout needs the real browser; happy-dom and jsdom do not implement line boxes, so the
// test runs by default wherever the harness's Chrome for Testing exists and skips elsewhere.
const chrome = join(
	homedir(),
	".agent-browser/browsers/chrome-149.0.7827.54/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing",
);
const hasChrome = existsSync(chrome);
const evidenceDirectory = (): string => {
	if (process.env.TUIC_MARKDOWN_TABLE_DIR) return process.env.TUIC_MARKDOWN_TABLE_DIR;
	// vitest.config.ts already points TMPDIR at the test scratch root.
	return mkdtempSync(join(tmpdir(), "markdown-table-"));
};
let directory = "";
// The page lives in this file, not beside it: a RED replay copies only test files onto the
// pre-fix tree, and a missing page made Vite serve the whole app instead. Vite serves the
// written copy from the checkout's ignored .tmp/, which the harness reaches by a relative path.
const fixtureHtml =
	'<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Markdown table words</title></head><body><div id="root"></div><script type="module" src="./page.jsx"></script></body></html>';
const fixtureJsx = String.raw`import { render } from 'solid-js/web';
import '/src/global.css';
import { ContentRenderer } from '/src/components/ui/ContentRenderer.tsx';
import mdStyles from '/src/components/MarkdownTab/MarkdownTab.module.css';
const source = '| Caratteristica | Piano base | Piano esteso | Piano avanzato | Piano completo |\n| --- | --- | --- | --- | --- |\n| Dimensione | Documento condiviso | Documento condiviso | Documento condiviso | Documento condiviso |\n| Capacità | Archivio disponibile | Archivio disponibile | Archivio disponibile | Archivio disponibile |\n| Controlli | Impostazioni generali | Impostazioni generali | Impostazioni generali | Impostazioni generali |\n';
const width = Number(new URLSearchParams(location.search).get('width') || 960);
document.body.style.margin = '0';
// The document viewer: ContentRenderer without tableActions inside the MarkdownTab scroll container.
// The AI Chat opt-in (tableActions) is the boundary that keeps its own scroll viewport.
render(() => <main style={{width:width+'px',display:'flex','flex-direction':'column'}}>
 <div id="document" class={mdStyles.content} style={{height:'420px'}}><ContentRenderer content={source} commentableBlocks/></div>
 <div id="chat" class={mdStyles.content} style={{height:'420px'}}><ContentRenderer content={source} tableActions={{copy:()=>{}}}/></div>
</main>,document.getElementById('root'));
const words = cell => {
 const out = [];
 const walker = document.createTreeWalker(cell, NodeFilter.SHOW_TEXT);
 for (let node = walker.nextNode(); node; node = walker.nextNode())
  for (const match of node.textContent.matchAll(/\S+/g)) {
   const range = document.createRange(); range.setStart(node, match.index); range.setEnd(node, match.index + match[0].length);
   out.push({word: match[0], lines: new Set([...range.getClientRects()].map(r => Math.round(r.top))).size});
  }
 return out;
};
const lines = cell => { const range = document.createRange(); range.selectNodeContents(cell); return new Set([...range.getClientRects()].map(r => Math.round(r.top))).size; };
const measure = id => {
 const container = document.getElementById(id);
 const table = container.querySelector('table');
 const scroller = container.querySelector('.chat-table-scroll') ?? table;
 const cells = [...table.querySelectorAll('th, td')].filter(cell => !cell.querySelector('button'));
 const last = table.querySelector('tr:last-child > :last-child');
 scroller.scrollLeft = scroller.scrollWidth;
 const revealed = last.getBoundingClientRect().right <= scroller.getBoundingClientRect().right + 1;
 return {
  cells: cells.map(cell => ({text: cell.textContent.trim(), lines: lines(cell), words: words(cell)})),
  container: {scrollWidth: container.scrollWidth, clientWidth: container.clientWidth},
  scroller: {scrollWidth: scroller.scrollWidth, clientWidth: scroller.clientWidth},
  revealed,
 };
};
setTimeout(() => {
 const main = document.querySelector('main');
 const result = {width, page: {scrollWidth: main.scrollWidth, clientWidth: main.clientWidth}, document: measure('document'), chat: measure('chat')};
 const output = document.createElement('pre'); output.id = 'geometry-result'; output.textContent = JSON.stringify(result); output.style.display = 'none'; document.body.append(output);
}, 1200);`;
let fixtureDirectory = "";
describe.skipIf(!hasChrome)("Markdown table words in the real ContentRenderer", () => {
	type Box = { scrollWidth: number; clientWidth: number };
	type Table = {
		cells: { text: string; lines: number; words: { word: string; lines: number }[] }[];
		container: Box;
		scroller: Box;
		revealed: boolean;
	};
	type Sample = { width: number; page: Box; document: Table; chat: Table };
	const samples: Sample[] = [];
	beforeAll(() => {
		directory = evidenceDirectory();
		const scratch = join(process.cwd(), ".tmp");
		mkdirSync(scratch, { recursive: true });
		fixtureDirectory = mkdtempSync(join(scratch, "markdown-table-page-"));
		writeFileSync(join(fixtureDirectory, "page.html"), fixtureHtml);
		writeFileSync(join(fixtureDirectory, "page.jsx"), fixtureJsx);
		const result = spawnSync(process.execPath, ["src/__tests__/browser/chatWrapGeometry.mjs"], {
			encoding: "utf8",
			timeout: 90000,
			env: {
				...process.env,
				TUIC_CHAT_WRAP_DIR: directory,
				TUIC_CHAT_WRAP_PAGE: `../../../.tmp/${basename(fixtureDirectory)}/page`,
				TUIC_CHAT_WRAP_WIDTHS: "320,390,1280",
				TUIC_CHAT_WRAP_PHASE: "table",
			},
		});
		if (result.status !== 0) throw new Error(result.stderr || String(result.error));
		samples.push(...JSON.parse(readFileSync(join(directory, "table.json"), "utf8")));
	}, 100000);
	afterAll(() => {
		if (fixtureDirectory) rmSync(fixtureDirectory, { recursive: true, force: true });
	});

	it("ordinaryDocumentTablePreservesWholeWordsAtNarrowWidths — catches the inherited break-word splitting Dimensione into Di/me/nsi/one", () => {
		expect(samples.map((sample) => sample.width)).toEqual([320, 390, 1280]);
		for (const sample of samples)
			for (const table of [sample.document, sample.chat])
				for (const cell of table.cells)
					for (const word of cell.words) expect.soft(word.lines, JSON.stringify({ width: sample.width, word })).toBe(1);
	});

	it("still wraps multiword cells between words — catches a nowrap fix that forces every cell onto one line", () => {
		const narrow = samples.find((sample) => sample.width === 320)!;
		expect(narrow.document.cells.some((cell) => cell.words.length > 1 && cell.lines > 1)).toBe(true);
	});

	it("scrolls a wide table inside the document, not the page — catches overflow that hides the last column or widens the viewer", () => {
		for (const sample of samples) {
			const context = JSON.stringify({ width: sample.width, page: sample.page, document: sample.document.container });
			expect.soft(sample.page.scrollWidth, context).toBeLessThanOrEqual(sample.page.clientWidth);
			expect
				.soft(sample.document.container.scrollWidth, context)
				.toBeLessThanOrEqual(sample.document.container.clientWidth);
			expect.soft(sample.document.revealed, context).toBe(true);
			expect.soft(sample.chat.revealed, context).toBe(true);
		}
		const narrow = samples.find((sample) => sample.width === 320)!;
		expect(narrow.document.scroller.scrollWidth).toBeGreaterThan(narrow.document.scroller.clientWidth);
	});
});
