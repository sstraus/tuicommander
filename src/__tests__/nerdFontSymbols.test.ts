import { readFileSync, statSync } from "fs";
import { resolve } from "path";
import { describe, expect, it } from "vitest";
import { FONT_FAMILIES } from "../stores/settings";

const ROOT = resolve(__dirname, "../..");
const CSS_PATH = resolve(ROOT, "src/global.css");

describe("Nerd Font Symbols", () => {
	// Catches: the @font-face missing, pointing at a path the app does not serve,
	// or the bundled woff2 replaced by a stub (an LFS pointer or empty file).
	it("global.css declares the symbol font from a bundled, non-trivial woff2", () => {
		const css = readFileSync(CSS_PATH, "utf-8");
		const face = [...css.matchAll(/@font-face\s*\{([^}]*)\}/g)]
			.map((match) => match[1])
			.find((body) => body.includes("font-family: 'Symbols Nerd Font Mono'"));
		expect(face, "@font-face for Symbols Nerd Font Mono missing from global.css").toBeDefined();
		const url = face?.match(/url\('(\/[^']+\.woff2)'\)/)?.[1];
		expect(url).toBe("/fonts/symbols-nerd-font-mono.woff2");
		expect(statSync(resolve(ROOT, "public", `.${url}`)).size).toBeGreaterThan(100_000);
	});

	it("every FONT_FAMILIES entry includes Symbols Nerd Font Mono before monospace", () => {
		for (const [name, family] of Object.entries(FONT_FAMILIES)) {
			const parts = family.split(",").map((s: string) => s.trim());
			const symbolIdx = parts.findIndex((p: string) => p.includes("Symbols Nerd Font Mono"));
			const monoIdx = parts.findIndex((p: string) => p === "monospace");
			expect(symbolIdx, `${name}: missing symbol font`).toBeGreaterThanOrEqual(0);
			expect(symbolIdx, `${name}: symbols must precede monospace`).toBeLessThan(monoIdx);
		}
	});
});
