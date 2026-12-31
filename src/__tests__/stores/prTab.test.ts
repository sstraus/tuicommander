import "../mocks/tauri";
import { beforeEach, expect, it, vi } from "vitest";

let prTabStore: typeof import("../../stores/prTab").prTabStore;
let cacheSizes: typeof import("../../stores/prTab")._prTabCacheSizes;

beforeEach(async () => {
	vi.resetModules();
	const mod = await import("../../stores/prTab");
	prTabStore = mod.prTabStore;
	cacheSizes = mod._prTabCacheSizes;
});

// Catches: reconstructible visit/read metadata growing beyond the eight clean review sessions.
it("bounds clean sessions and tracks to eight after visiting twenty PRs", () => {
	const repo = "/pr-cache-bounds";
	for (let number = 1; number <= 20; number++) {
		prTabStore.sessionFor(repo, number);
		prTabStore.markSeen(repo, number, number * 1000);
		prTabStore.claimRead(repo, number, "unchanged");
	}
	expect(cacheSizes()).toEqual({ sessions: 8, tracks: 8, drafts: 0 });
	expect(prTabStore.lastSeenAt(repo, 1)).toBeNull();
	expect(prTabStore.lastSeenAt(repo, 20)).toBe(20000);
	prTabStore.sessionFor(repo, 1);
	expect(prTabStore.claimRead(repo, 1, "unchanged")).toBe(true);
	expect(prTabStore.claimRead(repo, 1, "unchanged")).toBe(false);
	expect(cacheSizes()).toEqual({ sessions: 8, tracks: 8, drafts: 0 });
});

// Catches: clearing each composer retaining an empty key forever, or eviction deleting unsent text.
it("removes twenty cleared draft keys but keeps non-empty text across session eviction", () => {
	const repo = "/pr-draft-bounds";
	prTabStore.sessionFor(repo, 1);
	prTabStore.setDraft(repo, 1, "Unsent review comment");
	for (let number = 2; number <= 21; number++) {
		prTabStore.sessionFor(repo, number);
		prTabStore.setDraft(repo, number, "Temporary comment");
		prTabStore.setDraft(repo, number, "");
	}
	expect(cacheSizes().drafts).toBe(1);
	expect(prTabStore.draft(repo, 1)).toBe("Unsent review comment");
	expect(prTabStore.draft(repo, 2)).toBe("");
	prTabStore.setDraft(repo, 1, "");
	expect(cacheSizes().drafts).toBe(0);
});

// Catches: applying the clean-cache bound to unfinished line reviews and losing their drafts.
it("retains nine unfinished reviews and shrinks to eight after a review becomes clean", () => {
	const repo = "/pr-unfinished-bounds";
	const draft = { path: "src/example.ts", line: 4, side: "RIGHT" as const, body: "Unsent line review" };
	for (let number = 1; number <= 9; number++) prTabStore.sessionFor(repo, number).addDraft(draft);
	expect(cacheSizes()).toEqual({ sessions: 9, tracks: 9, drafts: 0 });
	const first = prTabStore.sessionFor(repo, 1);
	expect(first.drafts().map(({ key: _key, ...comment }) => comment)).toEqual([draft]);
	first.removeDraft(first.drafts()[0].key);
	prTabStore.sessionFor(repo, 9);
	expect(cacheSizes()).toEqual({ sessions: 8, tracks: 8, drafts: 0 });
	expect(
		prTabStore
			.sessionFor(repo, 2)
			.drafts()
			.map(({ key: _key, ...comment }) => comment),
	).toEqual([draft]);
});
