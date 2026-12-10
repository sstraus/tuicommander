import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { render, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";
import { chatFontSize } from "../../../__tests__/helpers/chatFontSize";
import type { WorkItemDetail } from "../../../types/work-items.gen";
import { PreviewDescription, type WorkItemPreview } from "../WorkItemPreview";

/** Vite compiles `:global(x)` to `x`; unwrap it here, nested parentheses included. */
function unwrapGlobal(css: string): string {
	let out = "";
	let index = 0;
	for (;;) {
		const start = css.indexOf(":global(", index);
		if (start < 0) return out + css.slice(index);
		out += css.slice(index, start);
		let depth = 1;
		let end = start + ":global(".length;
		for (; depth > 0; end++) {
			if (css[end] === "(") depth++;
			if (css[end] === ")") depth--;
		}
		out += css.slice(start + ":global(".length, end - 1);
		index = end;
	}
}

let styles: HTMLStyleElement[] = [];

/** The real cascade: the global markdown sheet first (it is imported by ContentRenderer), then the module. */
function loadStyles() {
	styles = [
		":root { --font-xs: 11px; --font-sm: 12px; --font-md: 13px; --font-lg: 15px; }",
		readFileSync(resolve(process.cwd(), "src/components/ui/markdown-content.css"), "utf8"),
		unwrapGlobal(readFileSync(resolve(process.cwd(), "src/components/shared/WorkItemPreview.module.css"), "utf8")),
	].map((text) => {
		const style = document.createElement("style");
		style.textContent = text;
		document.head.append(style);
		return style;
	});
}

afterEach(() => {
	for (const style of styles) style.remove();
	styles = [];
});

const BODY = "Some text.\n\n- [x] first check\n- [ ] second check\n";

function preview(body: string): WorkItemPreview {
	return {
		result: () => ({ detail: { body } as WorkItemDetail }),
		loading: () => false,
		load: () => {},
		reload: () => {},
		offers: () => false,
		act: async () => {},
	};
}

const px = (value: string) => Number.parseFloat(value);

/** The declared value that wins for `element`: Happy DOM resolves `em` against the wrong base,
 *  so em-sized declarations are read from the cascade (all matching selectors here share one specificity order). */
function declared(element: Element, name: string): string {
	let value = "";
	for (const sheet of Array.from(document.styleSheets))
		for (const rule of Array.from(sheet.cssRules))
			if (rule instanceof CSSStyleRule && element.matches(rule.selectorText))
				value = rule.style.getPropertyValue(name) || value;
	return value;
}

describe("PreviewDescription markdown typography", () => {
	// Catches: the global #markdown-content rule (15px, h2 1.5em, 2em list indent) overriding the 12px panel text.
	it("pr_preview_markdown_inherits_panel_font_size", async () => {
		loadStyles();
		const { container } = render(() => <PreviewDescription preview={preview(BODY)} />);
		await waitFor(() => expect(container.querySelector('#markdown-content input[type="checkbox"]')).not.toBeNull());
		// Happy DOM does not resolve `font-size: inherit`; the helper resolves the matching rules instead.
		const size = (element: Element) => px(chatFontSize(element as HTMLElement));
		const panel = size(container.querySelector(".markdown")!);
		const content = container.querySelector<HTMLElement>("#markdown-content")!;
		// Happy DOM's sanitizer drops the first rendered block (a heading here in the app); place one in the wrapper.
		content.insertAdjacentHTML("afterbegin", "<h2>Test plan</h2><p>Some text.</p>");
		const heading = size(content.querySelector("h2")!);
		const paragraph = size(content.querySelector("li")!);
		const list = content.querySelector("ul")!;
		const checkbox = content.querySelector('input[type="checkbox"]')!;

		expect(panel).toBe(12);
		expect(size(content)).toBe(panel);
		expect(paragraph).toBe(panel);
		// One step larger at most (--font-sm 12px -> --font-md 13px), never the viewer's 1.5em.
		expect(heading).toBeGreaterThan(panel);
		expect(heading).toBeLessThanOrEqual(13);
		// Compact indent: the viewer uses 2em.
		expect(declared(list, "padding-left")).toBe("1.4em");
		expect(getComputedStyle(content.querySelector("p")!).marginBottom).toBe("6px");
		// Text-size task checkbox (1em of its own font size), not the native control size.
		expect(declared(checkbox, "font-size")).toBe("inherit");
		expect(declared(checkbox, "width")).toBe("1em");
		expect(declared(checkbox, "height")).toBe("1em");
	});

	// Catches: the scoped override leaking into the full-size viewer and Tasks detail.
	it("keeps the full-size markdown sheet outside the preview", () => {
		loadStyles();
		const { container } = render(() => (
			<div id="markdown-content">
				<h2>Title</h2>
			</div>
		));
		const content = container.querySelector<HTMLElement>("#markdown-content")!;
		const root = getComputedStyle(content);
		expect(root.fontSize).toBe("15px");
		expect(root.paddingTop).toBe("16px");
		// Happy DOM resolves em against the wrong base, so only assert that the preview's absolute 13px is absent.
		expect(getComputedStyle(content.querySelector("h2")!).fontSize).not.toBe("13px");
	});
});
