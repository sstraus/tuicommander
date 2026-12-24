import { fireEvent, render, waitFor } from "@solidjs/testing-library";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { BranchDetail } from "../../components/GitPanel/types";
import { registerTauriCommand, registerVoidTauriCommands } from "../mocks/tauri";

vi.mock("../../components/SmartButtonStrip/SmartButtonStrip", () => ({ SmartButtonStrip: () => null }));
vi.mock("../../stores/toasts", () => ({ toastsStore: { add: vi.fn() } }));
vi.mock("../../stores/appLogger", () => ({
	appLogger: { debug: vi.fn(), info: vi.fn(), warn: vi.fn(), error: vi.fn() },
}));
vi.mock("../../components/SmartButtonStrip/SmartButtonStrip", () => ({ SmartButtonStrip: () => null }));

import { BranchesTab } from "../../components/GitPanel/BranchesTab";

const REPO = "/repo/branches-tab-test";

const branch = (over: Partial<BranchDetail>): BranchDetail => ({
	name: "main",
	is_current: false,
	is_remote: false,
	is_main: false,
	ahead: 0,
	behind: 0,
	upstream: null,
	last_commit_date: null,
	last_commit_message: null,
	last_commit_author: null,
	base_ahead: null,
	base_behind: null,
	base_branch: null,
	...over,
});

const BRANCHES = [
	branch({ name: "main", is_current: true, is_main: true, upstream: "origin/main" }),
	branch({ name: "feature/foo", upstream: "fork/feature/foo", ahead: 2 }),
	branch({ name: "origin/feature/bar", is_remote: true }),
];

async function runFromMenu(row: string, item: string): Promise<void> {
	const { findByText, getByText } = render(() => <BranchesTab repoPath={REPO} />);
	await findByText(row);
	fireEvent.contextMenu(getByText(row));
	fireEvent.click(getByText(item));
}

const runGit = vi.fn();
const gitRun = (args: string[]) => expect(runGit).toHaveBeenCalledWith({ path: REPO, args });

describe("BranchesTab push and fetch", () => {
	beforeEach(() => {
		runGit.mockReset().mockReturnValue({ success: true, stdout: "", stderr: "", exit_code: 0 });
		registerTauriCommand("run_git_command", runGit);
		registerTauriCommand("get_branches_detail", () => BRANCHES);
		registerTauriCommand("get_merged_branches", () => []);
		registerTauriCommand("get_recent_branches", () => []);
		registerVoidTauriCommands("list_base_ref_options");
	});

	it("pushes the clicked branch to its own upstream, not the checked-out one", async () => {
		await runFromMenu("feature/foo", "Push");
		await waitFor(() => gitRun(["push", "fork", "feature/foo:feature/foo"]));
	});

	it("fetches a remote branch with the remote and ref as separate arguments", async () => {
		await runFromMenu("origin/feature/bar", "Fetch");
		await waitFor(() => gitRun(["fetch", "origin", "feature/bar"]));
	});
});
