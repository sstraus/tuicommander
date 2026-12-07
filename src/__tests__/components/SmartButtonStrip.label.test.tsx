import "@testing-library/jest-dom/vitest";
import { fireEvent, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "../mocks/tauri";

const { execute } = vi.hoisted(() => ({ execute: vi.fn() }));
vi.mock("../../hooks/useSmartPrompts", () => ({
	useSmartPrompts: () => ({ canExecute: () => ({ ok: true }), executeSmartPrompt: execute }),
}));

import { SmartButtonStrip } from "../../components/SmartButtonStrip/SmartButtonStrip";
import { promptLibraryStore } from "../../stores/promptLibrary";

const prompt = (name: string) =>
	promptLibraryStore.createPrompt({
		name,
		content: "Label fixture",
		category: "custom",
		isFavorite: false,
		tags: ["smart", "label-test"],
		placement: ["pr-popover"],
		enabled: true,
	});

beforeEach(async () => {
	await promptLibraryStore.hydrate();
	vi.useFakeTimers();
	vi.clearAllMocks();
	execute.mockResolvedValue({ ok: true });
	for (const p of promptLibraryStore.getAllPrompts())
		if (p.tags?.includes("label-test")) promptLibraryStore.deletePrompt(p.id);
});
afterEach(async () => {
	await vi.runOnlyPendingTimersAsync();
	vi.useRealTimers();
});

describe("SmartButtonStrip fixed label whose default prompt is unavailable", () => {
	it("shows the name of the prompt it runs, not the label", async () => {
		// catches: a "Fix CI" button, whose prompt the filter hid, that runs the last-used prompt under that name
		const fixCi = prompt("Fix CI prompt");
		const review = prompt("Review prompt");
		promptLibraryStore.markAsUsed(review.id);
		const { getByRole, queryByRole } = render(() => (
			<SmartButtonStrip
				placement="pr-popover"
				repoPath="/fixture"
				label="Fix CI"
				defaultPromptId={fixCi.id}
				extraFilter={(p) => p.tags?.includes("label-test") === true && p.id !== fixCi.id}
			/>
		));
		expect(queryByRole("button", { name: "Fix CI" })).toBeNull();
		fireEvent.click(getByRole("button", { name: "Review prompt" }));
		await Promise.resolve();
		expect(execute).toHaveBeenCalledWith(expect.objectContaining({ id: review.id }), undefined);
	});
});
