import type { EditorView } from "@codemirror/view";
import { type Accessor, createEffect, createSignal, onCleanup } from "solid-js";
import type { QueuedCommand } from "../../hooks/usePty";
import { createPromptDraft } from "../../stores/promptDraft";
import { promptKeyAction } from "../../utils/promptKeybinding";

export interface ComposeEditor {
	view: EditorView;
	value: string;
	readonly selectionStart: number;
	readonly selectionEnd: number;
	readonly isConnected: boolean;
	focus: () => void;
	cancelDictation: () => void;
	setSelectionRange: (from: number, to: number) => void;
	setRangeText: (text: string, from: number, to: number, selection?: "end") => void;
}

export type ComposeDraft = ReturnType<typeof createPromptDraft>;
export interface ComposeCommand {
	name: string;
	description: string;
	input?: { hint?: string } | null;
	unavailable?: string;
	run?: () => unknown | Promise<unknown>;
	preserveDraft?: boolean;
}
export interface ComposeQueue {
	autoOpen?: boolean;
	enabled: Accessor<boolean>;
	send: (text: string) => void | boolean | Promise<void> | Promise<boolean | undefined>;
	count?: Accessor<number>;
	list?: () => Promise<QueuedCommand[]>;
	clear?: () => void | Promise<void>;
	remove?: (id: number) => void | Promise<void>;
	steer?: (id: number) => void | Promise<void>;
	canSteer?: Accessor<boolean>;
	recall?: () => Promise<string | null>;
}
export interface ComposeAttachment {
	name: string;
	src?: string;
	remove: () => void;
}
/** A host describes delivery capabilities; the control owns editing and submission. */
export interface ComposePort {
	send: (text: string) => void | boolean | Promise<void> | Promise<boolean | undefined>;
	draft?: Accessor<ComposeDraft>;
	identity?: Accessor<string>;
	focus?: { requested: Accessor<boolean>; consume: () => void };
	value?: Accessor<string>;
	setValue?: (value: string) => void;
	/** Capture a host-controlled native draft, including persistence after unmount. */
	captureValue?: () => { get: () => string; set: (text: string) => void };
	/** The pending delivery owns retry payloads instead of the editor. */
	clearOnDispatch?: boolean;
	blocked?: Accessor<boolean>;
	pending?: Accessor<boolean>;
	queue?: ComposeQueue;
	attachments?: {
		accept?: string;
		paste?: (event: ClipboardEvent, input: ComposeEditor) => void;
		items?: Accessor<ComposeAttachment[]>;
		pending?: Accessor<boolean>;
	} & (
		| { imageTags: true }
		| { imageTags?: false; pick: (files: File[], input: ComposeEditor) => void | Promise<void> }
	);
	commands?: Accessor<ComposeCommand[]>;
	onSubmitted?: (remaining: string) => void;
	onEscape?: () => void;
	dictation?: {
		sessionId: Accessor<string | null>;
		blocked?: Accessor<boolean>;
		onRecording?: (active: boolean) => void;
	};
	/** Native terminal keys are transport operations, not editor submit bindings. */
	inputKey?: (key: string) => boolean;
	sendLabel?: Accessor<string>;
	notice?: Accessor<string | null>;
	storageError?: Accessor<boolean>;
	repository?: {
		path: Accessor<string | null>;
		pinned: Accessor<boolean>;
		toggle: () => void;
		enabled: Accessor<boolean>;
	};
	context?: {
		available: Accessor<boolean>;
		usage: Accessor<{ size: number; used: number; cost?: { currency: string; amount: number } | null } | null>;
		open: Accessor<boolean>;
		setOpen: (open: boolean) => void;
		reset: Accessor<ComposeCommand | undefined>;
		compact: Accessor<ComposeCommand | undefined>;
	};
	settings?: {
		summary: Accessor<string>;
		/** What the button changes, when it is not model, reasoning and mode. */
		label?: string;
		open?: () => void;
		enabled: Accessor<boolean>;
		unavailable: Accessor<string>;
	};
	panel?: {
		pinned: Accessor<boolean>;
		persistent?: Accessor<boolean>;
		reserveMinimum?: Accessor<boolean>;
		toggle: () => void;
		dismiss: () => void;
	};
	steer?: { active: Accessor<boolean>; blocked?: Accessor<boolean>; run: ComposePort["send"] };
	stop?: { active: Accessor<boolean>; run: () => void | Promise<void> };
}

export function createComposeControl(
	port: Accessor<ComposePort>,
	input: Accessor<ComposeEditor | undefined>,
	createDraft: typeof createPromptDraft = createPromptDraft,
	mobile = false,
) {
	const local = createDraft();
	const draft = () => port().draft?.() ?? local;
	const value = () => port().value?.() ?? draft().text();
	const setValue = (text: string) => {
		if (port().setValue) port().setValue!(text);
		else draft().set(text);
	};
	const [pending, setPending] = createSignal(false);
	const [error, setError] = createSignal<string | null>(null);
	const [queueOpen, setQueueOpen] = createSignal(false);
	createEffect(() => {
		if ((port().queue?.count?.() ?? 0) === 0) setQueueOpen(false);
		else if (port().queue?.autoOpen) setQueueOpen(true);
	});
	const [queueItems, setQueueItems] = createSignal<QueuedCommand[]>([]);
	const [queuePending, setQueuePending] = createSignal(false);
	let disposed = false;
	onCleanup(() => {
		disposed = true;
	});
	const blocked = () =>
		pending() || queuePending() || !!port().pending?.() || !!port().blocked?.() || !!port().attachments?.pending?.();
	const hasContent = () => !!value().trim() || !!port().attachments?.items?.().length;
	const park = () => {
		input()?.cancelDictation();
		if (blocked()) return;
		draft().set(value());
		draft().parkOrSwap();
		setValue(draft().text());
		input()?.focus();
	};
	const parkLabel = () =>
		!draft().parked() ? "Park draft" : hasContent() ? "Swap parked draft" : "Restore parked draft";
	const submit = async (send = port().send) => {
		if (blocked() || !hasContent()) return;
		const host = port();
		const submitted = value();
		const owner = draft();
		owner.set(submitted);
		const target = owner.captureTarget();
		const controlled = host.captureValue?.();
		const identity = host.identity?.();
		const ownsDraft = owner.captureOwnership();
		const submittedImages = [...owner.images()];
		const submittedFiles = [...owner.files()];
		const currentHost = () =>
			!disposed &&
			draft() === owner &&
			(host.identity?.() === identity || (!identity && ownsDraft(host.identity?.() ?? "")));
		const complete = () => {
			if (controlled) target.set(controlled.get());
			else if (currentHost() && host.value) target.set(host.value());
			const remaining = target.complete(submitted, submittedImages, submittedFiles);
			if (controlled) controlled.set(remaining);
			else if (currentHost() && host.setValue) host.setValue(remaining);
			if (controlled || currentHost()) host.onSubmitted?.(remaining);
		};
		setPending(true);
		setError(null);
		try {
			const delivery = send(submitted);
			if (host.clearOnDispatch) complete();
			const accepted = await delivery;
			if (accepted !== false && !host.clearOnDispatch) complete();
		} catch (cause) {
			if (!disposed) setError(cause instanceof Error ? cause.message : String(cause));
		} finally {
			setPending(false);
		}
	};
	const [commandIndex, setCommandIndex] = createSignal(0);
	const [commandsDismissed, setCommandsDismissed] = createSignal(false);
	const commandText = () => value().match(/^\/(\S*)(?:\s([\s\S]*))?$/);
	const matchingCommands = () => {
		const typed = commandText();
		if (!typed || typed[2] !== undefined || commandsDismissed()) return [];
		return (port().commands?.() ?? []).filter((command) =>
			command.name.toLowerCase().startsWith(typed[1].toLowerCase()),
		);
	};
	createEffect(() => {
		value();
		setCommandIndex(0);
		setCommandsDismissed(false);
	});
	const chooseCommand = (command: ComposeCommand) => {
		setValue(`/${command.name} `);
		input()?.focus();
	};
	const send = async () => {
		input()?.cancelDictation();
		if (blocked()) return;
		const text = value();
		if (port().commands && text.startsWith("/")) {
			const typed = text.match(/^\/(\S+)(?:\s([\s\S]*))?$/);
			const commands = port().commands!();
			const name =
				typed?.[1] === "q" && commands.some((item) => item.name === "quit" && item.run) ? "quit" : typed?.[1];
			const command = commands.find((item) => item.name === name);
			if (!command && !typed?.[1].includes("/")) {
				setError(
					`${typed ? `/${typed[1]}` : "This command"} is not available. Available commands: ${commands.map((item) => `/${item.name}`).join(", ")}`,
				);
				return;
			}
			if (command?.run) {
				if (command.unavailable || typed?.[2]?.trim() || (port().attachments?.items?.().length && name !== "clear")) {
					setError(command.unavailable ?? `/${name} does not accept arguments or attachments.`);
					return;
				}
				const identity = port().identity?.();
				setPending(true);
				try {
					await command.run();
					if (!command.preserveDraft && port().identity?.() === identity && value() === text) setValue("");
				} catch (cause) {
					setError(cause instanceof Error ? cause.message : String(cause));
				} finally {
					setPending(false);
				}
				return;
			}
		}
		await submit();
	};
	const enqueue = () => {
		const queue = port().queue;
		if (queue?.enabled()) void submit(queue.send);
	};
	const loadQueue = async () => {
		const list = port().queue?.list;
		const identity = port().identity?.();
		if (!list) return;
		const items = await list();
		if (!disposed && port().identity?.() === identity) setQueueItems(items);
	};
	createEffect(() => {
		if (!queueOpen()) return;
		port().queue?.count?.();
		void loadQueue().catch((cause) => setError(String(cause)));
	});
	const queueAction = async (action: (() => void | Promise<void>) | undefined) => {
		if (!action || queuePending()) return;
		setQueuePending(true);
		setError(null);
		try {
			await action();
			await loadQueue();
		} catch (cause) {
			setError(cause instanceof Error ? cause.message : String(cause));
		} finally {
			setQueuePending(false);
		}
	};
	const onKeyDown = (event: KeyboardEvent) => {
		if (event.isComposing || event.keyCode === 229) return;
		const commands = matchingCommands();
		if (commands.length) {
			if (event.key === "Escape") {
				event.preventDefault();
				event.stopPropagation();
				setCommandsDismissed(true);
				return;
			}
			if (event.key === "ArrowDown" || event.key === "ArrowUp") {
				event.preventDefault();
				setCommandIndex((index) => (index + (event.key === "ArrowDown" ? 1 : commands.length - 1)) % commands.length);
				return;
			}
			const selected = commands[commandIndex()];
			if (
				selected &&
				(event.key === "Tab" || (event.key === "Enter" && !event.shiftKey && commandText()?.[1] !== selected.name))
			) {
				event.preventDefault();
				chooseCommand(selected);
				return;
			}
		}
		if (event.key === "Enter" && event.shiftKey && event.ctrlKey && port().queue?.enabled()) {
			event.preventDefault();
			enqueue();
			return;
		}
		const action = promptKeyAction(event, mobile);
		if (action === "park") {
			event.preventDefault();
			event.stopPropagation();
			if (!event.repeat) park();
			return;
		}
		if (action === "newline") {
			event.preventDefault();
			if (port().pending?.()) return;
			const editor = input();
			if (editor) editor.setRangeText("\n", editor.selectionStart, editor.selectionEnd, "end");
			return;
		}
		if (action === "send") {
			event.preventDefault();
			if (event.repeat) return;
			void send();
			return;
		}
		if (event.key === "ArrowUp" && !value() && port().queue?.recall && !blocked()) {
			event.preventDefault();
			const host = port();
			const owner = draft();
			const target = owner.captureTarget();
			const controlled = host.captureValue?.();
			const identity = host.identity?.();
			const recall = host.queue!.recall!;
			void queueAction(async () => {
				const recalled = await recall();
				if (recalled === null) return;
				const currentHost = !disposed && draft() === owner && host.identity?.() === identity;
				const current = controlled?.get() ?? (currentHost ? value() : target.text());
				const restored = current ? `${recalled}\n\n${current}` : recalled;
				target.set(restored);
				if (controlled) controlled.set(restored);
				else if (currentHost && host.setValue) host.setValue(restored);
			});
			return;
		}
		if (event.key === "Escape" && port().onEscape) {
			event.preventDefault();
			port().onEscape!();
			return;
		}
		if (port().inputKey?.(event.key)) event.preventDefault();
	};
	return {
		value,
		setValue,
		draft,
		pending,
		blocked,
		hasContent,
		error,
		setError,
		park,
		parkLabel,
		send,
		steer: () => {
			input()?.cancelDictation();
			const action = port().steer;
			if (action?.active() && !action.blocked?.()) return submit(action.run);
		},
		enqueue,
		onKeyDown,
		queueOpen,
		setQueueOpen,
		queueItems,
		queuePending,
		queueAction,
		matchingCommands,
		commandIndex,
		chooseCommand,
	};
}
