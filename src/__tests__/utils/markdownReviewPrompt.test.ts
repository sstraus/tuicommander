import { describe, expect, it } from "vitest";
import { buildMarkdownReviewPrompt } from "../../utils/markdownReviewPrompt";

describe("buildMarkdownReviewPrompt", () => {
	const lines = [
		{ line: 3, text: '- [x] fix "now"' },
		{ line: 9, text: "New text\r" },
	];

	// Catches: short answer-only changes still sending the agent back to read the file.
	it("inlines short changed lines and asks for no read when there are no tweak comments", () => {
		const prompt = buildMarkdownReviewPrompt("/r/a.md", 0, { ranges: "3, 9", lines });
		expect(prompt).toBe(
			'In /r/a.md the changed lines now read: L3 "- [x] fix \\"now\\""; L9 "New text". Treat these checkbox toggles and edited text as the user\'s answers without re-reading the file, and leave unrelated files unchanged.',
		);
		expect(prompt).not.toContain("\n");
	});

	// Catches: inlining text when tweak comments need a file edit, which requires reading it.
	it("keeps the range read when tweak comments must be applied", () => {
		const prompt = buildMarkdownReviewPrompt("/r/a.md", 1, { ranges: "3, 9", lines });
		expect(prompt).toContain("read changed lines 3, 9 with their enclosing sections");
		expect(prompt).not.toContain("L3");
	});

	// Catches: a change too large to inline losing its ranges.
	it("falls back to ranges when the backend sent no text", () => {
		const prompt = buildMarkdownReviewPrompt("/r/a.md", 0, { ranges: "3-40", lines: null });
		expect(prompt).toContain("read changed lines 3-40 with their enclosing sections");
	});
});
