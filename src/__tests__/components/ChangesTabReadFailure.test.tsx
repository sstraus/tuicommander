import { render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ChangesTab } from "../../components/GitPanel/ChangesTab";
import { repositoriesStore } from "../../stores/repositories";
import { mockInvoke } from "../mocks/tauri";

beforeEach(() => vi.clearAllMocks());
afterEach(() => repositoriesStore._testCancelPendingSave());

it("catches a failed working-tree read rendered as the 'No changes' empty state", async () => {
	repositoriesStore.add({ path: "/locked-repo", displayName: "Locked" });
	mockInvoke.mockRejectedValue("index.lock exists");
	render(() => <ChangesTab repoPath="/locked-repo" onOpenDiff={vi.fn()} />);
	expect(await screen.findByRole("alert")).toHaveTextContent("index.lock exists");
	expect(screen.queryByText("No changes")).not.toBeInTheDocument();
});
