import { createRoot } from "solid-js";
import { describe, expect, it } from "vitest";
import { mdTabsStore } from "../../stores/mdTabs";

describe("mdTabsStore browser tabs", () => {
	it("opens a new tab per call and records the committed URL and title", () => {
		createRoot((dispose) => {
			const a = mdTabsStore.addBrowser("http://localhost:1");
			const b = mdTabsStore.addBrowser();
			expect(a).not.toBe(b);
			expect(mdTabsStore.get(b)).toMatchObject({ type: "browser", url: "" });
			expect(mdTabsStore.updateBrowser(a, { url: "http://localhost:1/x", title: "X" })).toBe(true);
			expect(mdTabsStore.get(a)).toMatchObject({ url: "http://localhost:1/x", title: "X" });
			mdTabsStore.remove(a);
			expect(mdTabsStore.updateBrowser(a, { url: "y" })).toBe(false);
			mdTabsStore.remove(b);
			dispose();
		});
	});

	// Catches: an agent-opened page stealing focus from the tab the user is looking at.
	it("shows an agent-opened tab in the background, attached to its backend id", () => {
		createRoot((dispose) => {
			const user = mdTabsStore.addBrowser("http://localhost:2", "/repo");
			const agent = mdTabsStore.addBrowserBackground("http://localhost:3", "/repo", "7");
			expect(mdTabsStore.get(agent)).toMatchObject({ type: "browser", repoPath: "/repo", attachId: "7" });
			expect(mdTabsStore.getActive()?.id).toBe(user);
			mdTabsStore.remove(user);
			mdTabsStore.remove(agent);
			dispose();
		});
	});
});
