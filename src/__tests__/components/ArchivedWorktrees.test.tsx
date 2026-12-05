import { fireEvent, render } from "@solidjs/testing-library";
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../../invoke", () => ({
	invoke: vi.fn().mockResolvedValue(undefined),
}));

import { ArchivedWorktrees } from "../../components/WorktreeManager/ArchivedWorktrees";
import { invoke } from "../../invoke";

const checkout = (name: string, nonBuild: string[], clones: string[] = [], identical: string[] = []) => ({
	path: `/repo__wt/__archived/${name}`,
	name,
	branch: name,
	size_bytes: 4096,
	status: ["!! target/", ...nonBuild.map((path) => `!! ${path}`)],
	changed_entries: 0,
	ignored_entries: 1 + nonBuild.length,
	non_build_ignored: nonBuild,
	non_build_ignored_entries: nonBuild.length,
	cow_clone_ignored: clones,
	cow_clone_ignored_entries: clones.length,
	identical_to_main_ignored: identical,
	identical_to_main_ignored_entries: identical.length,
	blocked: null,
});

describe("ArchivedWorktrees", () => {
	beforeEach(() => {
		vi.mocked(invoke).mockReset();
	});

	// Catches: the user confirms the removal without seeing that it deletes an
	// ignored file no build regenerates, or the warning shows on build-only rows.
	it("names the ignored files that are not build output before the confirmation", async () => {
		vi.mocked(invoke).mockResolvedValue([
			checkout("with-env", [".env.local", "data/cache.sqlite"]),
			checkout("build-only", []),
		]);
		const { getByText, findByText, queryAllByText } = render(() => (
			<ArchivedWorktrees repos={[{ path: "/repo", name: "repo" }]} />
		));

		fireEvent.click(getByText("Show archived worktrees"));

		expect(await findByText("Ignored files that are not build output (2): .env.local, data/cache.sqlite")).toBeTruthy();
		expect(queryAllByText(/Ignored files that are not build output/)).toHaveLength(1);
		fireEvent.click(getByText("Remove archived worktrees (2)"));
		expect(await findByText(/every ignored file is deleted/)).toBeTruthy();
		expect(vi.mocked(invoke).mock.calls.every(([command]) => command === "list_archived_worktrees")).toBe(true);
	});

	// Catches: unmodified copy-on-write clones shown as ignored files that hold
	// their own data, or not shown at all, so the user cannot tell what removal loses.
	it("lists unmodified clones apart from ignored files with their own data", async () => {
		vi.mocked(invoke).mockResolvedValue([checkout("warmed", [".env.local"], [".mdkb/", ".claude/"])]);
		const { getByText, findByText, queryByText } = render(() => (
			<ArchivedWorktrees repos={[{ path: "/repo", name: "repo" }]} />
		));

		fireEvent.click(getByText("Show archived worktrees"));

		expect(await findByText("Ignored files that are not build output (1): .env.local")).toBeTruthy();
		expect(getByText("Unmodified copy-on-write clones, no data of their own (2): .mdkb/, .claude/")).toBeTruthy();
		expect(queryByText(/not build output \(3\)/)).toBeNull();
	});

	// Catches: files identical to the main checkout counted with the ignored files
	// that hold their own data, mixed with the clones, or not shown at all.
	it("lists files identical to the main checkout on their own line", async () => {
		vi.mocked(invoke).mockResolvedValue([checkout("copied", ["local.db"], [".mdkb/"], [".env.local", ".claude/"])]);
		const { getByText, findByText } = render(() => <ArchivedWorktrees repos={[{ path: "/repo", name: "repo" }]} />);

		fireEvent.click(getByText("Show archived worktrees"));

		expect(
			await findByText("Identical to the main checkout, no data of their own (2): .env.local, .claude/"),
		).toBeTruthy();
		expect(getByText("Ignored files that are not build output (1): local.db")).toBeTruthy();
		expect(getByText("Unmodified copy-on-write clones, no data of their own (1): .mdkb/")).toBeTruthy();
	});
});
