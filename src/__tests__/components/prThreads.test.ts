import { describe, expect, it } from "vitest";
import { groupThreads, waitsOnViewer } from "../../components/GitPanel/prThreads";
import type { ReviewThread } from "../../components/PrDiffTab/reviewThreads";

function thread(id: string, authors: string[], isResolved = false): ReviewThread {
	return {
		id,
		path: "src/a.rs",
		line: 3,
		originalLine: 3,
		diffSide: "RIGHT",
		isResolved,
		isOutdated: false,
		finding: null,
		comments: {
			pageInfo: { hasNextPage: false, endCursor: null },
			nodes: authors.map((login, i) => ({
				id: `${id}-${i}`,
				body: "x",
				author: { login, bot: false },
				createdAt: "2026-12-09T10:00:00Z",
			})),
		},
	};
}

describe("PR tab thread filters", () => {
	// Catches: "Mine" listing threads where the viewer already answered last.
	it("a thread the viewer answered last does not wait on the viewer", () => {
		expect(waitsOnViewer(thread("t", ["rev", "me"]), "me", "me")).toBe(false);
		expect(waitsOnViewer(thread("t", ["rev", "me", "rev"]), "me", "me")).toBe(true);
	});

	// Catches: "Mine" meaning "threads I started" instead of "threads waiting on me": a reviewer
	// sees every thread of a PR they never joined, the author sees none of theirs.
	it("a reviewer's open threads count only where the reviewer took part", () => {
		expect(waitsOnViewer(thread("t", ["other"]), "me", "author")).toBe(false);
		expect(waitsOnViewer(thread("t", ["me", "author"]), "me", "author")).toBe(true);
		expect(waitsOnViewer(thread("t", ["other"]), "author", "author")).toBe(true);
	});

	// Catches: resolved threads mixed into the open list, or kept under "Mine".
	it("keeps resolved threads apart and drops them under Mine", () => {
		const all = [thread("open", ["rev"]), thread("done", ["rev"], true)];
		const unresolved = groupThreads(all, "unresolved", "me", "me");
		expect(unresolved.open.map((t) => t.id)).toEqual(["open"]);
		expect(unresolved.resolved.map((t) => t.id)).toEqual(["done"]);
		const mine = groupThreads(all, "mine", "me", "me");
		expect(mine.open.map((t) => t.id)).toEqual(["open"]);
		expect(mine.resolved).toEqual([]);
	});
});
