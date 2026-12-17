// @vitest-environment jsdom
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, expect, it, vi } from "vitest";
import { ContentRenderer } from "../../components/ui/ContentRenderer";

afterEach(() => {
	cleanup();
	document.querySelector("style[data-comment-bar-test]")?.remove();
});

/** A CSS module as plain CSS: `:global(x)` becomes `x`; vitest keeps class names unscoped. */
function unwrapGlobal(css: string): string {
	let out = "";
	let from = 0;
	for (let start = css.indexOf(":global(", from); start >= 0; start = css.indexOf(":global(", from)) {
		let end = start + ":global(".length;
		for (let depth = 1; depth > 0; end++) {
			if (css[end] === "(") depth++;
			else if (css[end] === ")") depth--;
		}
		out += css.slice(from, start) + css.slice(start + ":global(".length, end - 1);
		from = end;
	}
	return out + css.slice(from);
}

function boxLeft(block: HTMLElement): string[] {
	const style = getComputedStyle(block);
	return [style.marginLeft, style.paddingLeft, style.borderLeftWidth, style.maxWidth];
}

const MARKERS = ["tweak-block-target", "tweak-block-highlight"];

// Catches: a block that scrolls in its own box (code block, diagram, document table) clipping the
// comment bar drawn left of it, and a bar drawn with a border or margin that moves the box
// CommentOverlay measures for its gutter.
it("draws the comment bar of a block that scrolls as a shadow that leaves the block in place", async () => {
	const css = (path: string) => readFileSync(resolve(process.cwd(), path), "utf8");
	const style = document.createElement("style");
	style.dataset.commentBarTest = "";
	style.textContent =
		css("src/components/ui/markdown-content.css") +
		unwrapGlobal(css("src/components/MarkdownTab/MarkdownTab.module.css"));
	document.head.append(style);
	const source = "Prose\n\n```sh\necho one\n```\n\n| Nr | Paket |\n| --- | --- |\n| F1 | interaktiv.workingcopy |";
	const doc = render(() => (
		<div class="content">
			<ContentRenderer content={source} />
		</div>
	));
	const chat = render(() => (
		<div class="content">
			<ContentRenderer content={source} tableActions={{ copy: vi.fn(), open: vi.fn() }} />
		</div>
	));
	await Promise.resolve();
	const root = doc.container.querySelector<HTMLElement>("#markdown-content")!;
	const diagram = document.createElement("div");
	diagram.className = "mermaid-diagram";
	root.append(diagram);
	const scrolling = [root.querySelector<HTMLElement>("pre")!, diagram, root.querySelector<HTMLElement>("table")!];
	const paragraph = root.querySelector<HTMLElement>("p")!;
	const chatTable = chat.container.querySelector<HTMLElement>("table")!;
	for (const block of scrolling) {
		const before = boxLeft(block);
		for (const marker of MARKERS) {
			block.classList.add(marker);
			expect(getComputedStyle(block).boxShadow, `${block.tagName} ${marker}`).toMatch(/^-2px 0(px)? 0(px)? /);
			expect(boxLeft(block), `${block.tagName} ${marker}`).toEqual(before);
			block.classList.remove(marker);
		}
		// A commented block keeps the comment's colour while hovered, as the bar of other blocks does.
		block.classList.add(...MARKERS);
		expect(getComputedStyle(block).boxShadow, block.tagName).toContain("--tweak-highlight");
		block.classList.remove(...MARKERS);
	}
	for (const marker of MARKERS) {
		// A chat table keeps its own scroll box, and a paragraph keeps its bar in the gutter.
		for (const block of [chatTable, paragraph]) {
			block.classList.add(marker);
			expect(getComputedStyle(block).boxShadow, `${block.tagName} ${marker}`).not.toMatch(/-2px/);
			block.classList.remove(marker);
		}
	}
});
