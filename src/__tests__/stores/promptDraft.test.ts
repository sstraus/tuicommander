import { afterEach, expect, it, vi } from "vitest";

const puts: unknown[] = [];
vi.mock("../../stores/promptDraftDatabase", () => ({
	ACTIVE_STORE: "active",
	PARKED_STORE: "parked",
	openPromptDraftDatabase: async () => ({
		transaction: () => {
			const transaction = {
				oncomplete: () => {},
				objectStore: () => ({
					put: (value: unknown) => {
						puts.push(value);
						queueMicrotask(() => transaction.oncomplete());
					},
					delete: () => {},
					// Nothing stored: hydration finds no draft.
					get: () => ({}),
				}),
			};
			return transaction;
		},
	}),
}));

const { createPromptDraft } = await import("../../stores/promptDraft");

afterEach(() => {
	vi.restoreAllMocks();
	puts.length = 0;
});

function hidePage(): void {
	Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "hidden" });
	document.dispatchEvent(new Event("visibilitychange"));
	delete (document as { visibilityState?: unknown }).visibilityState;
}

it("adds no page listener per draft owner", () => {
	// catches: each owner (one per sessionless Compose mount) adding pagehide and
	// visibilitychange listeners that are never removed.
	const added: string[] = [];
	for (const target of [document, globalThis]) {
		const original = target.addEventListener.bind(target);
		vi.spyOn(target, "addEventListener").mockImplementation((type, listener, options) => {
			added.push(type);
			original(type, listener, options);
		});
	}
	for (let owner = 0; owner < 20; owner += 1) createPromptDraft();
	expect(added.filter((type) => type === "pagehide" || type === "visibilitychange")).toEqual([]);
});

it("saves an unsaved edit when the page is hidden", async () => {
	// catches: the shared page listener no longer reaching an owner with a pending save.
	const draft = createPromptDraft();
	draft.activate("terminal:one");
	draft.set("unsent words");
	hidePage();
	await vi.waitFor(() => expect(puts).toEqual([expect.objectContaining({ text: "unsent words" })]));
});
