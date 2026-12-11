import { fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ChangesTab } from "../../components/GitPanel/ChangesTab";
import { repositoriesStore } from "../../stores/repositories";
import { mockInvoke } from "../mocks/tauri";

beforeEach(() => vi.clearAllMocks());
afterEach(() => repositoriesStore._testCancelPendingSave());

it("catches amend pre-filling only the subject, so the commit body is lost on amend", async () => {
	repositoriesStore.add({ path: "/amend-repo", displayName: "Amend" });
	mockInvoke.mockImplementation(async (cmd: string) => {
		if (cmd === "get_working_tree_status") return { staged: [], unstaged: [], untracked: [] };
		if (cmd === "get_commit_log")
			return [
				{
					hash: "h",
					parents: [],
					refs: [],
					author_name: "a",
					author_date: "d",
					subject: "feat: x",
					body: "Why x.\n\nMore.",
				},
			];
		return undefined;
	});
	render(() => <ChangesTab repoPath="/amend-repo" onOpenDiff={vi.fn()} />);
	fireEvent.click(await screen.findByRole("checkbox", { name: /Amend/ }));
	await waitFor(() =>
		expect((document.querySelector("textarea") as HTMLTextAreaElement).value).toBe("feat: x\n\nWhy x.\n\nMore."),
	);
});
