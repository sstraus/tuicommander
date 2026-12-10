import { fireEvent, render } from "@solidjs/testing-library";
import { describe, expect, it } from "vitest";
import { HunkExcerpt } from "../../components/PrDiffTab/HunkExcerpt";
import { parseHunk } from "../../components/PrDiffTab/threadHunk";

const HUNK = [
	"@@ -10,4 +10,5 @@ fn open()",
	" let a = 1;",
	"-let b = 2;",
	"+let b = 3;",
	"+let c = 4;",
	" let d = 5;",
	" let e = 6;",
].join("\n");

describe("thread hunk excerpt", () => {
	// Catches: removed lines advancing the new-side counter, so the commented line shows the wrong number.
	it("numbers added and context lines on the new side and removed lines on the old side", () => {
		const rows = parseHunk(HUNK);
		expect(rows.map((r) => `${r.kind}:${r.number}`)).toEqual([
			"ctx:10",
			"del:11",
			"add:11",
			"add:12",
			"ctx:13",
			"ctx:14",
		]);
	});

	// Catches: the excerpt starting at the top of the hunk, which hides the commented line (the last one).
	it("shows the last four lines and expands to the whole hunk", () => {
		const { getByTestId, getByRole } = render(() => <HunkExcerpt hunk={HUNK} />);
		const text = () => getByTestId("thread-hunk").textContent ?? "";
		expect(text()).toContain("let e = 6;");
		expect(text()).not.toContain("let a = 1;");
		fireEvent.click(getByRole("button", { name: "Show 2 more lines of context" }));
		expect(text()).toContain("let a = 1;");
	});
});
