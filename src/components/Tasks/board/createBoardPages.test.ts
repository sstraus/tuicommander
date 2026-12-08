import { createRoot } from "solid-js";
import { describe, expect, it } from "vitest";
import type { WorkItemProvider } from "../../../plugins/workItemProvider";
import type { WorkItemBoardPage } from "../../../types/work-items.gen";
import { createBoardPages } from "./createBoardPages";

const card = (id: string) =>
	({
		item: { reference: { providerId: "p", accountId: "a", id } },
		moves: [],
	}) as unknown as WorkItemBoardPage["lanes"][number]["cards"][number];

const page = (ids: string[], nextCursor: string | null = null): WorkItemBoardPage => ({
	board: { id: "b", name: "Board", fieldId: "f", columns: [{ id: "todo", name: "Todo", action: null }] },
	lanes: [{ columnId: "todo", cards: ids.map(card) }],
	nextCursor,
});

const ids = (value: WorkItemBoardPage | undefined) =>
	value?.lanes.flatMap((lane) => lane.cards.map((c) => c.item.reference.id));

describe("createBoardPages", () => {
	// Catches: a refresh merging with the previous page, so a closed or deleted card stayed on the board (review #89).
	it("drops a card the provider no longer returns when the board is refreshed", async () => {
		const responses = [page(["1", "2"]), page(["1"])];
		const provider = { board: async () => responses.shift() } as unknown as WorkItemProvider;
		await createRoot(async (dispose) => {
			const pages = createBoardPages();
			pages.select(provider, "b");
			await new Promise((resolve) => setTimeout(resolve, 0));
			expect(ids(pages.page())).toEqual(["1", "2"]);
			await pages.refresh();
			expect(ids(pages.page())).toEqual(["1"]);
			dispose();
		});
	});

	it("keeps earlier cards when the next page is appended", async () => {
		const responses = [page(["1"], "c2"), page(["2"])];
		const provider = { board: async () => responses.shift() } as unknown as WorkItemProvider;
		await createRoot(async (dispose) => {
			const pages = createBoardPages();
			pages.select(provider, "b");
			await new Promise((resolve) => setTimeout(resolve, 0));
			await pages.more();
			expect(ids(pages.page())?.sort()).toEqual(["1", "2"]);
			dispose();
		});
	});

	// Catches: a refresh re-reading only page one, which hides every card loaded from later pages.
	it("re-reads the pages already shown on refresh, dropping removed cards on every page", async () => {
		let removedOnSecondPage = false;
		const provider = {
			board: async (_id: string, request: { cursor: string | null }) =>
				request.cursor ? page(removedOnSecondPage ? ["3"] : ["3", "4"]) : page(["1", "2"], "c2"),
		} as unknown as WorkItemProvider;
		await createRoot(async (dispose) => {
			const pages = createBoardPages();
			pages.select(provider, "b");
			await new Promise((resolve) => setTimeout(resolve, 0));
			await pages.more();
			expect(ids(pages.page())?.sort()).toEqual(["1", "2", "3", "4"]);
			removedOnSecondPage = true;
			await pages.refresh();
			expect(ids(pages.page())?.sort()).toEqual(["1", "2", "3"]);
			dispose();
		});
	});
});
