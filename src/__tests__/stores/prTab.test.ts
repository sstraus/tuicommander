import "../mocks/tauri";
import { expect, it } from "vitest";
import { prTabStore } from "../../stores/prTab";

// Catches: an evicted PR reopening with no threads because its old read claim survives.
it("requests unchanged PR threads again after cache eviction without losing draft or visit", () => {
	const repo = "/review-cache-regression";
	prTabStore.sessionFor(repo, 1);
	prTabStore.setDraft(repo, 1, "Unsent review comment");
	prTabStore.markSeen(repo, 1, 1234);
	expect(prTabStore.claimRead(repo, 1, "unchanged-status")).toBe(true);
	prTabStore.sessionFor(repo, 1);
	expect(prTabStore.claimRead(repo, 1, "unchanged-status")).toBe(false);

	for (let pr = 2; pr <= 9; pr++) prTabStore.sessionFor(repo, pr);
	prTabStore.sessionFor(repo, 1);
	expect(prTabStore.claimRead(repo, 1, "unchanged-status")).toBe(true);
	expect(prTabStore.claimRead(repo, 1, "unchanged-status")).toBe(false);
	expect(prTabStore.draft(repo, 1)).toBe("Unsent review comment");
	expect(prTabStore.lastSeenAt(repo, 1)).toBe(1234);
});
