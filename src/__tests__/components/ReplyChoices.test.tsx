// @vitest-environment jsdom
import { fireEvent, render, waitFor } from "@solidjs/testing-library";
import { createSignal, Show } from "solid-js";
import { expect, it, vi } from "vitest";
import { ReplyChoices } from "../../components/AIChatPanel/ReplyChoices";
import { ContentRenderer } from "../../components/ui/ContentRenderer";

// Catches: transcript mutation, flattening nested labels, tri-state instead of binary toggles,
// duplicate submission, and losing the choices when formatted Markdown is temporarily hidden.
it("submits reply-local nested choices verbatim once and locks the reply", async () => {
	const source = "Choose:\n\n- [ ] **First**\n  - [x] Child `value`\n- [ ] Last";
	const send = vi.fn();
	const [raw, setRaw] = createSignal(false);
	const [sent, setSent] = createSignal(false);
	const view = render(() => (
		<ReplyChoices
			source={source}
			sent={sent()}
			onSend={(text) => {
				setSent(true);
				send(text);
			}}
		>
			<Show when={!raw()} fallback={<pre>{source}</pre>}>
				<ContentRenderer content={source} untrustedContent />
			</Show>
		</ReplyChoices>
	));
	const boxes = () => [...view.container.querySelectorAll<HTMLInputElement>('input[type="checkbox"]')];
	await waitFor(() => expect(boxes()).toHaveLength(3));
	expect(view.container.querySelector("li li input")).toBe(boxes()[1]);
	expect(boxes()[1].checked).toBe(true);
	fireEvent.click(boxes()[0]);
	fireEvent.click(boxes()[1]);
	await waitFor(() => expect(boxes()[1].checked).toBe(false));
	setRaw(true);
	await waitFor(() => expect(view.container.querySelector("pre")?.textContent).toBe(source));
	fireEvent.click(view.getByRole("button", { name: "Send choices" }));
	expect(send).toHaveBeenCalledExactlyOnceWith("Choices:\n- [x] **First**\n  - [ ] Child `value`\n- [ ] Last");
	setRaw(false);
	await waitFor(() => expect(boxes()).toHaveLength(3));
	await waitFor(() => expect(boxes().every((box) => box.disabled)).toBe(true));
	fireEvent.click(view.getByRole("button", { name: "Send choices" }));
	expect(send).toHaveBeenCalledTimes(1);
	expect(source).toBe("Choose:\n\n- [ ] **First**\n  - [x] Child `value`\n- [ ] Last");
});
