// @vitest-environment jsdom

import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("../../invoke", () => ({ invoke: vi.fn(async () => "# Notes\n") }));
vi.mock("@tauri-apps/api/event", () => ({
	emitTo: vi.fn().mockResolvedValue(undefined),
	listen: vi.fn().mockResolvedValue(vi.fn()),
	emit: vi.fn().mockResolvedValue(undefined),
}));

import { MarkdownTab } from "../../components/MarkdownTab/MarkdownTab";
import { editorTabsStore } from "../../stores/editorTabs";
import { type FileTab, mdTabsStore } from "../../stores/mdTabs";

afterEach(async () => {
	// Let the tab's focus animation frame run so jsdom's frame timer is not left pending.
	await new Promise((resolve) => setTimeout(resolve, 50));
	cleanup();
	mdTabsStore.clearAll();
	editorTabsStore.clearAll();
});

describe("Markdown tab Edit", () => {
	// Catches: Edit passes the worktree root as repoPath, so editor deduplication misses the
	// source tab that opened the rendered view and a second buffer for the same file opens.
	it("returns to the worktree editor tab that opened the rendered view", async () => {
		const editorId = editorTabsStore.add("/repo", "notes.md", undefined, { fsRoot: "/repo-worktree" });
		const mdId = mdTabsStore.add("/repo", "notes.md", "/repo-worktree");
		const { getByTitle } = render(() => <MarkdownTab tab={mdTabsStore.get(mdId) as FileTab} />);
		fireEvent.click(getByTitle("Edit file"));
		await waitFor(() => expect(editorTabsStore.state.activeId).toBe(editorId));
		const sources = Object.values(editorTabsStore.state.tabs).filter((tab) => tab.filePath === "notes.md");
		expect(sources.map((tab) => tab.id)).toEqual([editorId]);
		expect(sources[0]).toMatchObject({ repoPath: "/repo", fsRoot: "/repo-worktree" });
	});
});
