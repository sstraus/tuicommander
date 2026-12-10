// @vitest-environment jsdom

import { render, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { expect, it } from "vitest";
import { ContentRenderer } from "../../components/ui/ContentRenderer";

it("shows a retained reply image marker as unavailable without turning literal code into an image", () => {
	// The live ego PTY transcript ended its assistant reply with a standalone [image].
	const { container } = render(() => (
		<ContentRenderer
			content={"PTY evidence ends.\n\n[image]\n\n```text\n[image]\n```\n\nMention [image] inline."}
			chatImages
			incremental
			untrustedContent
		/>
	));
	expect(Array.from(container.querySelectorAll("p, code"), (node) => node.textContent)).toEqual([
		"PTY evidence ends.",
		"Image unavailable: the original could not be loaded or was not retained.",
		"[image]",
		"Mention [image] inline.",
	]);
	expect(container.querySelector("img")).toBeNull();
});

it("keeps selected figures between their paragraphs, without guessing a path or rendering an incomplete directive", async () => {
	const first = '```chat-image\n{"caption":"Before","path":"https://example.test/a.png","source":"Browser capture"}\n';
	const second = '```chat-image\n{"caption":"After"}\n```';
	const [text, setText] = createSignal(`Observation.\n\n${first}`);
	const { container, unmount } = render(() => (
		<ContentRenderer content={text()} incremental untrustedContent chatImages />
	));
	expect(container.querySelector("figure")).toBeNull();
	const whole = `Observation.\n\n${first}\`\`\`\n\nProposed fix.\n\n${second}\n\nDone.`;
	setText(whole);
	async function assertFigures(root: HTMLElement) {
		await waitFor(() => expect(root.querySelectorAll("figure")).toHaveLength(2));
		expect(Array.from(root.querySelectorAll("p, figcaption"), (node) => node.textContent)).toEqual([
			"Observation.",
			"BeforeBrowser capture",
			"Proposed fix.",
			"After",
			"Done.",
		]);
		expect(root.querySelectorAll("img")).toHaveLength(0);
		expect(root.querySelectorAll("figure")[0].textContent).toContain("Image unavailable");
	}
	await assertFigures(container);
	unmount();
	const reopened = render(() => <ContentRenderer content={whole} incremental untrustedContent chatImages />);
	await assertFigures(reopened.container);
});
