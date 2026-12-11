import { describe, expect, it } from "vitest";
import { countNewComments, prStatusKey } from "../../components/GitPanel/prBadge";

const at = (login: string, createdAt: string) => ({ author: { login }, createdAt });

describe("PR tab badge", () => {
	// Catches: the viewer's own replies lighting the badge, or a bot comment being ignored.
	it("counts human and bot comments after the last visit, never the viewer's own", () => {
		const seen = Date.parse("2026-12-09T10:00:00Z");
		const comments = [
			at("rev", "2026-12-09T09:00:00Z"),
			at("rev", "2026-12-09T10:01:00Z"),
			at("review-bot[bot]", "2026-12-09T10:02:00Z"),
			at("me", "2026-12-09T10:03:00Z"),
		];
		expect(countNewComments(comments, seen, "me")).toBe(2);
	});

	// Catches: a PR never shown counting its whole history as new.
	it("counts nothing before the first visit", () => {
		expect(countNewComments([at("rev", "2026-12-09T10:01:00Z")], null, "me")).toBe(0);
	});

	// Catches: a status key that ignores the thread count, so a resolve elsewhere never triggers a read.
	it("changes the status key when the unresolved count changes at the same update time", () => {
		const base = { updated_at: "2026-12-09T10:00:00Z", unresolved_threads: 2 };
		expect(prStatusKey(base)).not.toBe(prStatusKey({ ...base, unresolved_threads: 1 }));
	});
});
