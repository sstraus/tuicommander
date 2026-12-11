import { listen } from "@tauri-apps/api/event";
import { expect, it, vi } from "vitest";

const handlers: Record<string, (payload: unknown) => void> = {};
const transactions: { oncomplete?: () => void }[] = [];
const saved: { key: string; value: { text: string } }[] = [];
vi.mock("../../stores/promptDraftDatabase", () => ({
	ACTIVE_STORE: "active",
	PARKED_STORE: "parked",
	openPromptDraftDatabase: async () => ({
		transaction: () => {
			const transaction = {
				objectStore: () => ({
					get: () => ({}),
					put: (value: { text: string }, key: string) => saved.push({ key, value }),
					delete: () => {},
				}),
				oncomplete: undefined as (() => void) | undefined,
			};
			transactions.push(transaction);
			return transaction;
		},
	}),
}));
// The shared native event seam: subscribeEvents registers each handler through Tauri `listen`.
vi.mocked(listen).mockImplementation(async (event, handler) => {
	handlers[event] = (payload) => (handler as (e: { payload: unknown }) => void)({ payload });
	return () => {};
});
const { terminalPromptDraft } = await import("../../stores/terminalPromptDraft");

// Catches: closed-session owners retained forever, or removed before their final active save.
it("releases closed session owners after their final save while retaining open owners", async () => {
	const open = terminalPromptDraft("still-open");
	await vi.waitFor(() => expect(handlers["session-closed"]).toBeTypeOf("function"));
	const closing = terminalPromptDraft("closing");
	closing.set("unsent edit");
	handlers["session-closed"]({ session_id: "closing" });
	await vi.waitFor(() =>
		expect(saved).toEqual([{ key: "terminal:closing", value: expect.objectContaining({ text: "unsent edit" }) }]),
	);
	expect(terminalPromptDraft("closing")).toBe(closing);
	for (const transaction of transactions) transaction.oncomplete?.();
	await vi.waitFor(() => expect(terminalPromptDraft("closing")).not.toBe(closing));
	expect(terminalPromptDraft("still-open")).toBe(open);
});

// Catches: closing an untouched owner turns the not-yet-hydrated empty draft into a delete.
it("does not write or delete an untouched draft when closed before hydration", async () => {
	const id = "reopened-before-hydration";
	terminalPromptDraft(id);
	await Promise.resolve(); // readonly requests are deliberately held by this fixture
	const beforeClose = transactions.length;
	const { closeTerminalPromptDraft } = await import("../../stores/terminalPromptDraft");
	const closing = closeTerminalPromptDraft(id);
	await Promise.resolve();
	for (const transaction of transactions.slice(beforeClose)) transaction.oncomplete?.();
	await closing;
	expect(transactions).toHaveLength(beforeClose);
});
