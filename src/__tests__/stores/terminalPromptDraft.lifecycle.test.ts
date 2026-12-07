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
const { terminalPromptDraft, terminalPromptDraftOwnerCount } = await import("../../stores/terminalPromptDraft");

// Catches: closed-session owners retained forever, or removed before their final active save.
it("releases closed session owners after their final save while retaining open owners", async () => {
	const open = terminalPromptDraft("still-open");
	await vi.waitFor(() => expect(handlers["session-closed"]).toBeTypeOf("function"));
	for (let index = 0; index < 12; index++) {
		const id = `closed-${index}`;
		terminalPromptDraft(id).set(`unsent ${index}`);
		handlers["session-closed"]({ session_id: id });
	}
	expect(terminalPromptDraftOwnerCount()).toBe(13);
	await Promise.resolve();
	expect(saved).toHaveLength(12);
	for (const transaction of transactions) transaction.oncomplete?.();
	await vi.waitFor(() => expect(terminalPromptDraftOwnerCount()).toBe(1));
	expect(terminalPromptDraft("still-open")).toBe(open);
	expect(saved[11]).toMatchObject({ key: "terminal:closed-11", value: { text: "unsent 11" } });
});
