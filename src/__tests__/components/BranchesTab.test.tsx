import { fireEvent, render, waitFor } from "@solidjs/testing-library";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { BranchDetail } from "../../components/GitPanel/types";
import { registerTauriCommand, registerVoidTauriCommands } from "../mocks/tauri";

vi.mock("../../components/SmartButtonStrip/SmartButtonStrip", () => ({ SmartButtonStrip: () => null }));
vi.mock("../../stores/toasts", () => ({ toastsStore: { add: vi.fn() } }));
vi.mock("../../stores/appLogger", () => ({
	appLogger: { debug: vi.fn(), info: vi.fn(), warn: vi.fn(), error: vi.fn() },
}));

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
	push_remote: null,
	fetch_remote: null,
	fetch_ref: null,
	...over,
});

const BRANCHES = [
	branch({ name: "main", is_current: true, is_main: true, upstream: "origin/main", push_remote: "origin" }),
	branch({
		name: "feature/foo",
		upstream: "team/fork/mirror/feature",
		push_remote: "team/fork",
		fetch_remote: "team/fork",
		fetch_ref: "refs/heads/feature",
		ahead: 2,
	}),
	branch({ name: "new-work" }),
	branch({ name: "local-work", push_remote: ".", fetch_remote: ".", fetch_ref: "refs/heads/main" }),
	branch({
		name: "url-work",
		push_remote: "https://example.test/fork.git",
		fetch_remote: "https://example.test/fork.git",
		fetch_ref: "refs/heads/fix",
	}),
	branch({ name: "team/fork/mirror/bar", is_remote: true, fetch_remote: "team/fork" }),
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

	it("pushes the clicked branch to its configured remote, not the checked-out one", async () => {
		await runFromMenu("feature/foo", "Push");
		await waitFor(() => gitRun(["push", "team/fork", "refs/heads/feature/foo"]));
	});

	it("keeps a local tracking branch in this repository instead of falling back to origin", async () => {
		await runFromMenu("local-work", "Push");
		await waitFor(() => gitRun(["push", ".", "refs/heads/local-work"]));
	});

	it("keeps a URL remote upstream when no tracking ref resolves", async () => {
		await runFromMenu("url-work", "Push");
		await waitFor(() => gitRun(["push", "https://example.test/fork.git", "refs/heads/url-work"]));
	});

	it("sets the upstream when the branch has none", async () => {
		await runFromMenu("new-work", "Push");
		await waitFor(() => gitRun(["push", "-u", "origin", "refs/heads/new-work"]));
	});

	it("fetches a local branch's configured upstream ref, not its tracking ref", async () => {
		await runFromMenu("feature/foo", "Fetch");
		await waitFor(() => gitRun(["fetch", "team/fork", "refs/heads/feature"]));
	});

	it("fetches the remote of a remote-only branch", async () => {
		await runFromMenu("team/fork/mirror/bar", "Fetch");
		await waitFor(() => gitRun(["fetch", "team/fork"]));
	});
});
