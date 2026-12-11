// @vitest-environment jsdom
import { cleanup, fireEvent, render, waitFor, within } from "@solidjs/testing-library";
import { createSignal } from "solid-js";

import { afterEach, beforeAll, expect, it, vi } from "vitest";
import { Transcript } from "../../components/AIChatPanel/Transcript";
import type { AcpTranscriptEntry } from "../../stores/acpTranscript";

beforeAll(async () => {
	const { activityStore } = await import("../../stores/activityStore");
	await activityStore.hydrate();
});
afterEach(cleanup);

// Catches: the shared transcript not wiring choices to its owning conversation,
// or a second conversation with the same message id inheriting choice state.
it.each([false, true])("routes choices only to the owning transcript (mobile=%s)", async (mobile) => {
	const source = "- [ ] **One**\n  - [x] Child\n- [ ] Two";
	const entries: AcpTranscriptEntry[] = [{ id: "same-id", kind: "agent", text: source }];
	const sendHere = vi.fn();
	const sendElsewhere = vi.fn();
	const view = render(() => (
		<>
			<section aria-label="Current conversation">
				<Transcript
					mobile={mobile}
					entries={() => entries}
					busy={() => false}
					emptyMessage=""
					onSuggestion={sendHere}
				/>
			</section>
			<section aria-label="Other conversation">
				<Transcript
					mobile={mobile}
					entries={() => entries}
					busy={() => false}
					emptyMessage=""
					onSuggestion={sendElsewhere}
				/>
			</section>
		</>
	));
	const here = view.getByRole("region", { name: "Current conversation" });
	const elsewhere = view.getByRole("region", { name: "Other conversation" });
	await waitFor(() => expect(here.querySelectorAll('input[type="checkbox"]')).toHaveLength(3));
	fireEvent.click(here.querySelector<HTMLInputElement>('input[type="checkbox"]')!);
	await waitFor(() => expect(within(here).getByRole("button", { name: "Send choices" })).toBeTruthy());
	fireEvent.click(within(here).getByRole("button", { name: "Send choices" }));
	expect(sendHere).toHaveBeenCalledExactlyOnceWith("Choices:\n- [x] **One**\n  - [x] Child\n- [ ] Two");
	expect(sendElsewhere).not.toHaveBeenCalled();
	expect(elsewhere.querySelector<HTMLInputElement>('input[type="checkbox"]')?.checked).toBe(false);
	expect(entries[0]).toEqual({ id: "same-id", kind: "agent", text: "- [ ] **One**\n  - [x] Child\n- [ ] Two" });
});

// Catches: removing and recreating a reply row resets its one-shot submission latch.
it("keeps sent choices locked when the reply row is recreated", async () => {
	const reply: AcpTranscriptEntry = { id: "reply", kind: "agent", text: "Choose:\n\n- [ ] One" };
	const [entries, setEntries] = createSignal([reply]);
	const send = vi.fn();
	const view = render(() => <Transcript entries={entries} busy={() => false} emptyMessage="" onSuggestion={send} />);
	await waitFor(() => expect(view.getByRole("checkbox")).toBeTruthy());
	fireEvent.click(view.getByRole("checkbox"));
	fireEvent.click(view.getByRole("button", { name: "Send choices" }));
	expect(send).toHaveBeenCalledExactlyOnceWith("Choices:\n- [x] One");
	setEntries([]);
	await waitFor(() => expect(view.queryByRole("checkbox")).toBeNull());
	setEntries([{ ...reply }]);
	await waitFor(() => expect(view.getByRole<HTMLInputElement>("checkbox").disabled).toBe(true));
	expect(view.queryByRole("button", { name: "Send choices" })).toBeNull();
});
