import "@testing-library/jest-dom/vitest";
import { fireEvent, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "../mocks/tauri";

const { execute } = vi.hoisted(() => ({ execute: vi.fn() }));
vi.mock("../../hooks/useSmartPrompts", () => ({
	useSmartPrompts: () => ({
		canExecute: (prompt: { name: string }) => ({ ok: prompt.name !== "Unavailable", reason: "Missing context" }),
		executeSmartPrompt: execute,
	}),
}));

import { SmartButtonStrip } from "../../components/SmartButtonStrip/SmartButtonStrip";
import { appLogger } from "../../stores/appLogger";
import { promptLibraryStore, type SmartPlacement } from "../../stores/promptLibrary";

const prompt = (name: string, enabled = true, placement: SmartPlacement = "file-context") =>
	promptLibraryStore.createPrompt({
		name,
		content: "Geometry fixture",
		category: "custom",
		isFavorite: false,
		tags: ["smart", "geometry-test"],
		placement: [placement],
		enabled,
	});
const mount = (props = {}) =>
	render(() => (
		<SmartButtonStrip
			placement="file-context"
			repoPath="/fixture"
			extraFilter={(p) => p.tags?.includes("geometry-test") ?? false}
			{...props}
		/>
	));

beforeEach(async () => {
	await promptLibraryStore.hydrate();
	vi.useFakeTimers();
	vi.clearAllMocks();
	execute.mockResolvedValue({ ok: true });
	for (const p of promptLibraryStore.getAllPrompts())
		if (p.tags?.includes("geometry-test")) promptLibraryStore.deletePrompt(p.id);
});
afterEach(async () => {
	await vi.runOnlyPendingTimersAsync();
	vi.useRealTimers();
	vi.restoreAllMocks();
});

describe("SmartButtonStrip shared controls preserve actions", () => {
	it("runs the configured default with its context instead of the first prompt", async () => {
		prompt("First");
		const selected = prompt("Selected default");
		const busy = vi.fn();
		const { getByRole } = mount({
			defaultPromptId: selected.id,
			contextVariables: () => ({ branch: "feature" }),
			onBusyChange: busy,
		});
		fireEvent.click(getByRole("button", { name: "Selected default" }));
		await Promise.resolve();
		expect(busy).toHaveBeenLastCalledWith(false);
		expect(execute).toHaveBeenCalledWith(expect.objectContaining({ id: selected.id }), { branch: "feature" });
	});

	it("runs the prompt its fixed label names, not the last one used", async () => {
		// catches: a "Fix CI" button that sends whatever prompt was run last
		const fixCi = prompt("Fix CI prompt", true, "pr-popover");
		const review = prompt("Review prompt", true, "pr-popover");
		promptLibraryStore.markAsUsed(review.id);
		const { getByRole } = mount({ placement: "pr-popover", label: "Fix CI", defaultPromptId: fixCi.id });
		fireEvent.click(getByRole("button", { name: "Fix CI" }));
		await Promise.resolve();
		expect(execute).toHaveBeenCalledWith(expect.objectContaining({ id: fixCi.id }), undefined);
	});

	it("runs the chosen menu item and makes it the next main action", async () => {
		prompt("First");
		const chosen = prompt("Second");
		const { getByTitle, getByRole, queryByRole } = mount();
		fireEvent.click(getByTitle("More agent actions"));
		fireEvent.click(getByRole("button", { name: "Second" }));
		await Promise.resolve();
		expect(execute).toHaveBeenCalledWith(expect.objectContaining({ id: chosen.id }), undefined);
		expect(queryByRole("button", { name: "First" })).toBeNull();
		expect(getByRole("button", { name: "Second" })).toBeInTheDocument();
	});

	it("runs the first start from the main part, then the prompt picked from the menu", async () => {
		// catches: a fixed label hiding which action the main part runs, or a start that a prompt pick cannot replace
		// A placement of its own: the last pick is remembered per placement across mounts.
		const picked = prompt("Review it", true, "issue-popover");
		const autofix = vi.fn();
		const { getByTitle, getByRole } = mount({
			placement: "issue-popover",
			label: "Work on it",
			variant: "primary",
			starts: [{ id: "autofix", label: "Auto-fix in worktree", onSelect: autofix }],
		});
		fireEvent.click(getByRole("button", { name: "Work on it" }));
		expect(autofix).toHaveBeenCalledOnce();
		expect(execute).not.toHaveBeenCalled();
		fireEvent.click(getByTitle("More agent actions"));
		fireEvent.click(getByRole("button", { name: "Review it" }));
		await Promise.resolve();
		fireEvent.click(getByRole("button", { name: "Work on it" }));
		await Promise.resolve();
		expect(autofix).toHaveBeenCalledOnce();
		expect(execute).toHaveBeenCalledTimes(2);
		expect(execute).toHaveBeenLastCalledWith(expect.objectContaining({ id: picked.id }), undefined);
	});

	it("explains why the main action is disabled instead of showing its description", () => {
		prompt("Unavailable");
		const { getByRole } = mount();
		const action = getByRole("button", { name: "Unavailable" });
		expect(action).toBeDisabled();
		expect(action).toHaveAttribute("title", "Missing context");
	});

	it("keeps busy and unavailable actions disabled rather than executing twice", async () => {
		const active = prompt("Active");
		prompt("Unavailable");
		let finish!: (value: { ok: boolean }) => void;
		execute.mockImplementation(
			() =>
				new Promise((resolve) => {
					finish = resolve;
				}),
		);
		const { getByRole, getByTitle } = mount({ defaultPromptId: active.id });
		const mainAction = getByRole("button", { name: "Active" });
		fireEvent.click(mainAction);
		expect(mainAction).toBeDisabled();
		fireEvent.click(getByTitle("More agent actions"));
		expect(getByRole("button", { name: "Unavailable" })).toBeDisabled();
		expect(execute).toHaveBeenCalledTimes(1);
		finish({ ok: true });
		await Promise.resolve();
		expect(mainAction).not.toBeDisabled();
	});

	// Catches: the strip's outer rejection bypasses the shared prompt result path.
	it("reports structured execution rejections through onError", async () => {
		prompt("Merge in main");
		const onError = vi.fn();
		const failure = { code: "agent_error", message: "Agent could not start" };
		const logged = vi.spyOn(appLogger, "error").mockImplementation(() => 0);
		execute.mockRejectedValue(failure);
		const { getByRole } = mount({ onError });
		fireEvent.click(getByRole("button", { name: "Merge in main" }));
		await Promise.resolve();
		expect(onError).toHaveBeenLastCalledWith("agent_error: Agent could not start");
		expect(logged).toHaveBeenCalledWith("prompts", 'SmartButtonStrip "Merge in main" failed', failure);
	});

	it("dismisses the menu on an outside click without executing a prompt", () => {
		prompt("First");
		prompt("Other");
		const { getByTitle, queryByRole } = mount();
		fireEvent.click(getByTitle("More agent actions"));
		expect(queryByRole("button", { name: "Other" })).toBeInTheDocument();
		fireEvent.mouseDown(document.body);
		expect(queryByRole("button", { name: "Other" })).toBeNull();
		expect(execute).not.toHaveBeenCalled();
	});
});
