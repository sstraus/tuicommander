import { createComponent, createRoot } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { createPromptDraft } from "../../stores/promptDraft";
import { ComposePanel } from "../ComposePanel/ComposePanel";
import { type ComposePort, createComposeControl } from "./composeControlLogic";

const writes = vi.hoisted(() => [] as { key: string; text: string }[]);
vi.mock("../../stores/promptDraftDatabase", () => ({
	ACTIVE_STORE: "active",
	PARKED_STORE: "parked",
	openPromptDraftDatabase: async () => ({
		transaction: () => {
			const transaction = {
				oncomplete: () => {},
				objectStore: () => ({
					put: (value: { text: string }, key: string) => {
						writes.push({ key, text: value.text });
						queueMicrotask(() => transaction.oncomplete());
					},
					delete: () => queueMicrotask(() => transaction.oncomplete()),
					get: () => ({}),
				}),
			};
			return transaction;
		},
	}),
}));

const disposers: (() => void)[] = [];
afterEach(() => {
	for (const dispose of disposers.splice(0)) dispose();
	writes.length = 0;
});
function mount(port: ComposePort) {
	return createRoot((dispose) => {
		disposers.push(dispose);
		return {
			control: createComposeControl(
				() => port,
				() => undefined,
			),
			dispose,
		};
	});
}
function deferred<T>() {
	let resolve!: (value: T) => void;
	const promise = new Promise<T>((done) => {
		resolve = done;
	});
	return { promise, resolve };
}

it("does not persist a plain box into the new AI Chat draft key", async () => {
	// F1: a sessionless reply must not overwrite the persisted new-chat draft.
	const { control } = mount({ send: () => {} });
	control.setValue("private provider reply");
	control.park();
	await control.draft().flush();
	expect(writes).toEqual([]);
});

it("removes delivered text from its captured conversation after switch and disposal", async () => {
	// F5: reopening A must not offer its already delivered prompt a second time.
	const draft = createPromptDraft();
	draft.activate("A");
	draft.set("send once");
	let identity = "A";
	const delivery = deferred<void>();
	const { control, dispose } = mount({ draft: () => draft, identity: () => identity, send: () => delivery.promise });
	const sending = control.send();
	draft.activate("B");
	identity = "B";
	draft.set("keep B");
	dispose();
	delivery.resolve();
	await sending;
	expect(draft.text()).toBe("keep B");
	draft.activate("A");
	expect(draft.text()).toBe("");
	await draft.flush();
});

it("puts a withdrawn queued prompt into its captured conversation after switch and disposal", async () => {
	// F6: withdrawing from A's queue must not lose the prompt or insert it in B.
	const draft = createPromptDraft();
	draft.activate("A");
	let identity = "A";
	const recall = deferred<string | null>();
	const { control, dispose } = mount({
		draft: () => draft,
		identity: () => identity,
		send: () => {},
		queue: { enabled: () => true, send: () => {}, recall: () => recall.promise },
	});
	control.onKeyDown(new KeyboardEvent("keydown", { key: "ArrowUp" }));
	draft.activate("B");
	identity = "B";
	draft.set("keep B");
	dispose();
	recall.resolve("withdrawn from A");
	await vi.waitFor(() => expect(control.queuePending()).toBe(false));
	expect(draft.text()).toBe("keep B");
	draft.activate("A");
	expect(draft.text()).toBe("withdrawn from A");
	await draft.flush();
});

const panelControl = vi.hoisted(() => ({ current: undefined as ReturnType<typeof createComposeControl> | undefined }));
vi.mock("./ComposeControl", () => ({
	ComposeControl: (props: { port: ComposePort }) => {
		panelControl.current = createComposeControl(
			() => props.port,
			() => undefined,
		);
		return null;
	},
}));

it("closing Compose during a pending send clears the terminal draft", async () => {
	const delivery = deferred<void>();
	let terminalDraft = "send once";
	const dispose = createRoot((dispose) => {
		createComponent(ComposePanel, {
			isOpen: () => true,
			initialText: () => terminalDraft,
			onClose: () => {},
			onSend: () => delivery.promise,
			onEnqueue: () => {},
			canEnqueue: () => false,
			queuedCount: () => 0,
			onClearQueue: () => {},
			onLoadQueue: async () => [],
			onRemoveQueued: () => {},
			onTextChange: (text) => {
				terminalDraft = text;
			},
			onSubmitted: (text) => {
				terminalDraft = text;
			},
			pinned: () => false,
			onTogglePin: () => {},
			onDismiss: () => {},
			focusRequest: () => 0,
		});
		return dispose;
	});
	disposers.push(dispose);
	const sending = panelControl.current!.send();
	dispose();
	delivery.resolve();
	await sending;
	expect(terminalDraft).toBe("");
});
