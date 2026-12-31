import type { Accessor } from "solid-js";
import { type Component, createEffect, createMemo, createSignal, on, onCleanup } from "solid-js";
import type { QueuedCommand } from "../../hooks/usePty";
import { createPromptDraft } from "../../stores/promptDraft";
import { terminalPromptDraft } from "../../stores/terminalPromptDraft";
import { cx } from "../../utils";
import { IMAGE_FILE_ACCEPT } from "../../utils/pastedImage";
import { ComposeControl } from "../shared/ComposeControl";
import type { ComposeEditor } from "../shared/composeControlLogic";
import s from "./ComposePanel.module.css";

export interface ComposePanelProps {
	isOpen: Accessor<boolean>;
	/** PTY identity, shared with the mobile composer. */
	sessionId?: string;
	initialText: Accessor<string>;
	onClose: () => void;
	onSend: (text: string) => void | Promise<void>;
	/** Hand the text to the backend's idle gate instead of typing it now. */
	onEnqueue: (text: string) => void | Promise<void>;
	/** False for a plain shell: only an agent has a composer worth waiting for. */
	canEnqueue: Accessor<boolean>;
	/** Commands already waiting for this session's next idle window. */
	queuedCount: Accessor<number>;
	onClearQueue: () => void | Promise<void>;
	/** Read the queued commands themselves — only called while the list is open. */
	onLoadQueue: () => Promise<QueuedCommand[]>;
	/** Drop a single queued command by id. */
	onRemoveQueued: (id: number) => void | Promise<void>;
	/** Use the existing backend Send now path for a supported queue entry. */
	onSteerQueued?: (id: number) => void | Promise<void>;
	/** A native question must be answered before steering. */
	canSteerQueued?: Accessor<boolean>;
	/** Withdraw the newest host-owned user prompt, or return null if delivery already won. */
	onRecallQueued?: () => Promise<string | null>;
	onTextChange?: (text: string) => void;
	/** Host applies successful-submit cleanup to its shared draft and current editor. */
	onSubmitted?: (remainingDraft: string) => void;
	/** Pinned: the panel stays open after send and Esc, and takes its own slot
	 *  under the terminal instead of overlaying it. */
	pinned: Accessor<boolean>;
	/** The host requires this input: hide controls that would close or undock it. */
	persistent?: Accessor<boolean>;
	/** Desktop CLI reserves only the minimum; additional content overlays the grid. */
	reserveMinimum?: Accessor<boolean>;
	onTogglePin: () => void;
	/** The close button: closes the panel even when pinned, unlike Esc. */
	onDismiss: () => void;
	/** Bumped to move the caret into the editor while the panel stays open. */
	focusRequest: Accessor<number>;
	/** Explicit host replacement (for example a smart prompt), independent of typing. */
	textRequest?: Accessor<number>;
	/** Register insertion into the current editor selection for host typing handoffs. */
	onInsertText?: (insert: ((text: string) => boolean) | undefined) => void;
}

export const ComposePanel: Component<ComposePanelProps> = (props) => {
	const [editor, setEditor] = createSignal<ComposeEditor>();
	const [text, setText] = createSignal(props.initialText());
	const draft = createMemo(() => (props.sessionId ? terminalPromptDraft(props.sessionId) : createPromptDraft()));
	const update = (value: string) => {
		setText(value);
		props.onTextChange?.(value);
	};
	let disposed = false;
	onCleanup(() => {
		disposed = true;
	});
	createEffect(
		on(props.isOpen, (open) => {
			if (!open) return;
			update(props.initialText());
			let inner = 0;
			const outer = requestAnimationFrame(() => {
				inner = requestAnimationFrame(() => editor()?.focus());
			});
			onCleanup(() => {
				cancelAnimationFrame(outer);
				if (inner) cancelAnimationFrame(inner);
			});
		}),
	);
	createEffect(
		on(
			() => props.textRequest?.(),
			() => {
				update(props.initialText());
				editor()?.focus();
			},
			{ defer: true },
		),
	);
	props.onInsertText?.((value) => {
		const input = editor();
		if (!input) return false;
		input.setRangeText(value, input.selectionStart, input.selectionEnd, "end");
		input.focus();
		return true;
	});
	onCleanup(() => props.onInsertText?.(undefined));
	return (
		<div
			class={cx(
				s.panel,
				props.isOpen() && s.panelOpen,
				props.pinned() && s.panelPinned,
				props.reserveMinimum?.() && s.panelMinimum,
			)}
			onMouseDown={(event) => event.stopPropagation()}
			onFocusOut={(event) => {
				if (
					!props.isOpen() ||
					props.pinned() ||
					(props.reserveMinimum?.() && window.matchMedia("(min-width: 601px)").matches)
				)
					return;
				const next = event.relatedTarget;
				if (next instanceof Node && event.currentTarget.contains(next)) return;
				if (next instanceof Element && next.closest("[data-terminal-container]")) return;
				requestAnimationFrame(() => {
					if (props.isOpen()) editor()?.focus();
				});
			}}
		>
			<ComposeControl
				ref={setEditor}
				focusRequest={props.focusRequest}
				label="Compose"
				placeholder=""
				litWhenEmpty
				port={{
					draft,
					identity: () => props.sessionId ?? "",
					value: text,
					setValue: update,
					// The host draft outlives this panel while a send or recall is pending.
					captureValue: () => ({ get: () => (disposed ? props.initialText() : text()), set: update }),
					send: props.onSend,
					onSubmitted: props.onSubmitted,
					onEscape: props.onClose,
					queue: {
						enabled: props.canEnqueue,
						send: props.onEnqueue,
						count: props.queuedCount,
						list: props.onLoadQueue,
						clear: props.onClearQueue,
						remove: props.onRemoveQueued,
						steer: props.onSteerQueued,
						canSteer: props.canSteerQueued,
						recall: props.onRecallQueued,
					},
					attachments: { accept: IMAGE_FILE_ACCEPT, imageTags: true },
					panel: {
						pinned: props.pinned,
						persistent: props.persistent,
						reserveMinimum: props.reserveMinimum,
						toggle: props.onTogglePin,
						dismiss: props.onDismiss,
					},
				}}
			/>
		</div>
	);
};
