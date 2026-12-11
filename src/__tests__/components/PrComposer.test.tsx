import { fireEvent, render, waitFor } from "@solidjs/testing-library";
import { describe, expect, it, vi } from "vitest";
import "../mocks/tauri";
import { PrComposer } from "../../components/GitPanel/PrComposer";
import type { WorkItemPreview } from "../../components/shared/WorkItemPreview";
import { prTabStore } from "../../stores/prTab";

function preview(act: WorkItemPreview["act"]): WorkItemPreview {
	return {
		result: () => undefined,
		loading: () => false,
		load: () => {},
		reload: () => {},
		offers: (kind) => kind === "comment",
		act,
	};
}

describe("PR tab composer", () => {
	// Catches: a draft lost when the focus moves to another worktree and back (the tab remounts).
	it("keeps the draft per PR across a remount", () => {
		const first = render(() => <PrComposer repoPath="/r" prNumber={1} preview={preview(vi.fn())} />);
		fireEvent.input(first.getByRole("textbox"), { target: { value: "half a thought" } });
		first.unmount();
		const other = render(() => <PrComposer repoPath="/r" prNumber={2} preview={preview(vi.fn())} />);
		expect((other.getByRole("textbox") as HTMLTextAreaElement).value).toBe("");
		other.unmount();
		const again = render(() => <PrComposer repoPath="/r" prNumber={1} preview={preview(vi.fn())} />);
		expect((again.getByRole("textbox") as HTMLTextAreaElement).value).toBe("half a thought");
		prTabStore.setDraft("/r", 1, "");
	});

	// Catches: a failed post clearing the draft, or a sent draft left in the box.
	it("posts the comment through the provider and clears the draft only on success", async () => {
		const act = vi.fn().mockRejectedValueOnce(new Error("rate limited")).mockResolvedValueOnce(undefined);
		const { getByRole, findByText } = render(() => <PrComposer repoPath="/r" prNumber={3} preview={preview(act)} />);
		const box = getByRole("textbox") as HTMLTextAreaElement;
		fireEvent.input(box, { target: { value: "Looks good" } });
		fireEvent.click(getByRole("button", { name: "Comment" }));
		await findByText("rate limited");
		expect(box.value).toBe("Looks good");
		fireEvent.click(getByRole("button", { name: "Comment" }));
		await waitFor(() => expect(box.value).toBe(""));
		expect(act).toHaveBeenLastCalledWith({ kind: "comment", value: "Looks good" });
	});
});
