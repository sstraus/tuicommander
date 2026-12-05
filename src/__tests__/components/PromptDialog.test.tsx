import { fireEvent, render } from "@solidjs/testing-library";
import { describe, expect, it, vi } from "vitest";
import { PromptDialog } from "../../components/PromptDialog/PromptDialog";

describe("PromptDialog", () => {
	// Catches: the document-level Enter handler submitting the typed value while Cancel holds focus (review #88).
	it("does not confirm on Enter while the Cancel button is focused", () => {
		const onConfirm = vi.fn();
		const { getByRole } = render(() => (
			<PromptDialog visible={true} title="Name" defaultValue="abc" onConfirm={onConfirm} onClose={() => {}} />
		));
		fireEvent.keyDown(getByRole("button", { name: "Cancel" }), { key: "Enter" });
		expect(onConfirm).not.toHaveBeenCalled();
	});

	it("confirms the trimmed value on Enter in the input", () => {
		const onConfirm = vi.fn();
		const onClose = vi.fn();
		const { getByRole } = render(() => (
			<PromptDialog visible={true} title="Name" defaultValue=" abc " onConfirm={onConfirm} onClose={onClose} />
		));
		fireEvent.keyDown(getByRole("textbox"), { key: "Enter" });
		expect(onConfirm).toHaveBeenCalledWith("abc");
		expect(onClose).toHaveBeenCalled();
	});
});
