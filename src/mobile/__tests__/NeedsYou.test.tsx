import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { afterEach, expect, it, vi } from "vitest";
import { registerTauriCommand } from "../../__tests__/mocks/tauri";
import { waitingItemsStore } from "../../stores/waitingItems";
import { NeedsYou } from "../components/NeedsYou";
import type { SessionInfo } from "../useSessions";

// Catches a phone entry that only counts sessions or leaves resolved backend items on screen.
afterEach(cleanup);
it("triages live backend checks alongside the session question and opens the waiting session", async () => {
	const check = {
		id: "story:mobile-qa",
		kind: "manual_check",
		title: "Verify the new layout",
		detail: "Check the phone layout",
		options: [],
		project: "/work/tuicommander",
		planId: null,
		story: null,
	};
	let items = [check];
	registerTauriCommand("boss_attention", () => ({
		items,
		health: [],
		warnings: [],
		fabbrica: { state: "absent", console: null },
	}));
	const session = {
		session_id: "review-terminal",
		display_name: "Reviewer",
		cwd: "/work/tuicommander",
		state: { awaiting_input: true, question_text: "Proceed with the review?" },
	} as SessionInfo;
	const navigate = vi.fn();
	const view = render(() => <NeedsYou sessions={[session]} onNavigate={navigate} />);
	const toggle = await view.findByRole("button", { name: "Needs you (2)" });
	expect(view.queryByRole("button", { name: /Reviewer/ })).toBeNull();
	await fireEvent.click(toggle);
	expect(view.getByText("Verify the new layout")).toBeTruthy();
	await fireEvent.click(view.getByRole("button", { name: /Reviewer/ }));
	expect(navigate).toHaveBeenCalledWith("review-terminal");

	items = [];
	await waitingItemsStore.refresh();
	await waitFor(() => expect(view.queryByText("Verify the new layout")).toBeNull());
	expect(view.getByRole("button", { name: "Needs you (1)" })).toBeTruthy();
});
