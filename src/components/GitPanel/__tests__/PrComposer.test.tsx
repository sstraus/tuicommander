import { fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { expect, it } from "vitest";
import type { WorkItemAction } from "../../../types/work-items.gen";
import type { WorkItemPreview } from "../../shared/WorkItemPreview";
import { PrComposer } from "../PrComposer";

it("writes the PR comment only with the Comment button, never with a key", async () => {
	const written: WorkItemAction[] = [];
	const preview: WorkItemPreview = {
		result: () => undefined,
		loading: () => false,
		load: () => {},
		reload: () => {},
		offers: () => true,
		act: async (action) => {
			written.push(action);
		},
	};
	render(() => <PrComposer repoPath="/composer-keys" prNumber={42} preview={preview} />);
	const field = screen.getByRole("textbox", { name: "Comment" }) as HTMLTextAreaElement;
	fireEvent.input(field, { target: { value: "Check the empty list" } });

	for (const key of [{}, { shiftKey: true }, { metaKey: true }, { ctrlKey: true }])
		fireEvent.keyDown(field, { key: "Enter", ...key });
	expect(written).toEqual([]);
	expect(field.value).toBe("Check the empty list");

	fireEvent.click(screen.getByRole("button", { name: "Comment" }));
	await expect.poll(() => field.value).toBe("");
	expect(written).toEqual([{ kind: "comment", value: "Check the empty list" }]);
});

it("keeps the sending state and the error of a comment on the PR that sent it", async () => {
	const [prNumber, setPrNumber] = createSignal(1);
	let refuse: (cause: Error) => void = () => {};
	const preview: WorkItemPreview = {
		result: () => undefined,
		loading: () => false,
		load: () => {},
		reload: () => {},
		offers: () => true,
		act: () =>
			new Promise((_, reject) => {
				refuse = reject;
			}),
	};
	render(() => <PrComposer repoPath="/composer-switch" prNumber={prNumber()} preview={preview} />);
	const type = (value: string) => fireEvent.input(screen.getByRole("textbox"), { target: { value } });
	const sendButton = () => screen.getAllByRole("button").at(-1) as HTMLButtonElement;
	const seen: [number, string | null, boolean, string | null][] = [];
	const look = () =>
		seen.push([
			prNumber(),
			sendButton().textContent,
			sendButton().disabled,
			screen.queryByRole("alert")?.textContent ?? null,
		]);

	type("For the first PR");
	fireEvent.click(sendButton());
	look();
	setPrNumber(2);
	type("For the second PR");
	look();
	setPrNumber(1);
	look();
	setPrNumber(2);
	refuse(new Error("GitHub refused the comment"));
	await new Promise((resolve) => setTimeout(resolve));
	look();
	setPrNumber(1);
	look();

	expect(seen).toEqual([
		[1, "Sending…", true, null],
		[2, "Comment", false, null],
		[1, "Sending…", true, null],
		[2, "Comment", false, null],
		[1, "Comment", false, "GitHub refused the comment"],
	]);
});
