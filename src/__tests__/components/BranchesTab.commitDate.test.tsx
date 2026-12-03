import { render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BranchesTab } from "../../components/GitPanel/BranchesTab";
import type { BranchDetail } from "../../components/GitPanel/types";
import { invoke } from "../../invoke";

vi.mock("../../invoke", () => ({ invoke: vi.fn() }));
vi.mock("../../components/SmartButtonStrip/SmartButtonStrip", () => ({ SmartButtonStrip: () => null }));

const branch: BranchDetail = {
	name: "fixture-branch",
	is_current: true,
	is_remote: false,
	is_main: true,
	ahead: null,
	behind: null,
	upstream: null,
	last_commit_date: null,
	last_commit_message: "Branch date fixture",
	last_commit_author: "Local Fixture",
	base_ahead: null,
	base_behind: null,
	base_branch: null,
};

async function renderBranchDate(value: string | null) {
	vi.mocked(invoke).mockImplementation(async (command) => {
		if (command === "get_branches_detail") return [{ ...branch, last_commit_date: value }];
		return [];
	});
	const { findByText, unmount } = render(() => <BranchesTab repoPath="/repo/commit-date" />);
	const name = await findByText(branch.name);
	return { row: name.closest("[title]"), unmount };
}

afterEach(() => vi.restoreAllMocks());

const authorAndMessage = "Author: Local Fixture\nMessage: Branch date fixture";

describe("BranchesTab commit date rows", () => {
	it.each([null, "", "0", "2026-02-30 12:00:00 +0000", "2026-02-30T12:00:00Z"])(
		"omits date metadata without hiding author or message: %s",
		async (value) => {
			const { row } = await renderBranchDate(value);
			expect(row?.getAttribute("title")).toBe(`${branch.name}\n${authorAndMessage}`);
			expect(row?.textContent).toBe(branch.name);
		},
	);

	it.each([
		["2026-12-02 05:04:14 +0100", "2026-12-02T04:04:14.000Z"],
		["2026-12-01 23:44:00 -0330", "2026-12-02T03:14:00.000Z"],
		["2026-12-02T05:04:14+01:00", "2026-12-02T04:04:14.000Z"],
		["2026-12-02T04:04:14.000Z", "2026-12-02T04:04:14.000Z"],
		["2024-02-29", "2024-02-29T00:00:00.000Z"],
	])("uses the correct local date and age for %s", async (value, expected) => {
		const instant = new Date(expected);
		// Check both sides of the 24-hour boundary so an offset shift either way is visible.
		const clock = vi.spyOn(Date, "now");
		for (const [seconds, age] of [
			[86_399, "today"],
			[86_400, "1d ago"],
		] as const) {
			clock.mockReturnValue(instant.getTime() + seconds * 1000);
			const { row, unmount } = await renderBranchDate(value);
			expect(row?.getAttribute("title")).toBe(
				`${branch.name}\nLast commit: ${instant.toLocaleDateString()}\n${authorAndMessage}`,
			);
			expect(row?.textContent).toBe(`${branch.name}${age}`);
			unmount();
		}
	});
});
