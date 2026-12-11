import { fireEvent, render, waitFor } from "@solidjs/testing-library";
import { beforeEach, describe, expect, it, vi } from "vitest";

const { invokeMock, bump } = vi.hoisted(() => ({ invokeMock: vi.fn(), bump: vi.fn() }));
vi.mock("../../invoke", () => ({ invoke: invokeMock }));
vi.mock("../../stores/repositories", () => ({ repositoriesStore: { bumpGitRevision: bump } }));

import { DetachedWorktreeRow } from "../../components/Sidebar/DetachedWorktreeRow";
import type { DetachedWorktree } from "../../hooks/useRepository";

const checkout: DetachedWorktree = {
	path: "/work/scratch/integ",
	head: "0e7e2e6aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
	short_head: "0e7e2e6",
	directory_name: "integ",
	state: "detached",
};

const call = (action: string, extra: Record<string, unknown> = {}) => [
	"resolve_detached_worktree_cmd",
	{ repoPath: "/repo", worktreePath: checkout.path, action, ...extra },
];

function confirmBranch(view: ReturnType<typeof render>, name: string) {
	const input = view.getByPlaceholderText("Branch name") as HTMLInputElement;
	fireEvent.input(input, { target: { value: name } });
	fireEvent.keyDown(input, { key: "Enter" });
}

describe("DetachedWorktreeRow", () => {
	beforeEach(() => {
		invokeMock.mockReset();
		bump.mockReset();
	});

	// Catches: reattach sent for the wrong checkout or without the typed branch, or no sidebar refresh.
	it("reattaches the checkout to the branch name typed in the dialog", async () => {
		invokeMock.mockResolvedValue({ outcome: "reattached" });
		const view = render(() => <DetachedWorktreeRow repoPath="/repo" checkout={checkout} />);
		fireEvent.click(view.getByTestId("detached-worktree-reattach"));
		confirmBranch(view, "integ-merge");
		await waitFor(() => expect(bump).toHaveBeenCalledWith("/repo"));
		expect(invokeMock).toHaveBeenCalledWith(...call("reattach", { branch: "integ-merge" }));
	});

	// Catches: removal on the first click, or a commit on no branch dropped without an explicit choice.
	it("asks before dropping a commit on no branch and can save it in a branch first", async () => {
		invokeMock.mockResolvedValueOnce({ outcome: "head_not_on_any_ref", head: checkout.head });
		const view = render(() => <DetachedWorktreeRow repoPath="/repo" checkout={checkout} />);
		fireEvent.click(view.getByTestId("detached-worktree-remove"));
		expect(invokeMock).not.toHaveBeenCalled();
		fireEvent.click(view.getByTestId("detached-worktree-remove"));
		await waitFor(() => expect(view.getByTestId("detached-worktree-unreferenced")).toHaveTextContent("0e7e2e6"));
		expect(invokeMock).toHaveBeenCalledExactlyOnceWith(...call("remove"));
		expect(bump).not.toHaveBeenCalled();

		invokeMock.mockResolvedValueOnce({ outcome: "removed" });
		fireEvent.click(view.getByTestId("detached-worktree-save-remove"));
		confirmBranch(view, "saved-integ");
		await waitFor(() => expect(bump).toHaveBeenCalledWith("/repo"));
		expect(invokeMock).toHaveBeenLastCalledWith(...call("remove", { branch: "saved-integ" }));
	});

	// Catches: "Remove anyway" not passing the explicit permission, or a git refusal swallowed.
	it("removes anyway only on the explicit choice and shows a refusal", async () => {
		invokeMock
			.mockResolvedValueOnce({ outcome: "head_not_on_any_ref", head: checkout.head })
			.mockRejectedValueOnce(new Error("Git refused removal: contains modified or untracked files"));
		const view = render(() => <DetachedWorktreeRow repoPath="/repo" checkout={checkout} />);
		fireEvent.click(view.getByTestId("detached-worktree-remove"));
		fireEvent.click(view.getByTestId("detached-worktree-remove"));
		fireEvent.click(await view.findByTestId("detached-worktree-force-remove"));
		expect(await view.findByTestId("detached-worktree-error")).toHaveTextContent("modified or untracked");
		expect(invokeMock).toHaveBeenLastCalledWith(...call("remove", { allowUnreferencedHead: true }));
		expect(bump).not.toHaveBeenCalled();
	});
});
