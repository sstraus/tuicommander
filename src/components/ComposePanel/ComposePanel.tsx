import { defaultKeymap, history, historyKeymap, insertNewline } from "@codemirror/commands";
import { drawSelection, EditorView, keymap } from "@codemirror/view";
import { createCodeMirror } from "solid-codemirror";
import {
	type Accessor,
	type Component,
	createEffect,
	createMemo,
	createSignal,
	For,
	on,
	onCleanup,
	Show,
} from "solid-js";
import type { QueuedCommand } from "../../hooks/usePty";
import { createPromptDraft } from "../../stores/promptDraft";
import { terminalPromptDraft } from "../../stores/terminalPromptDraft";
import { cx } from "../../utils";
import { IMAGE_FILE_ACCEPT } from "../../utils/pastedImage";
import { promptKeyAction } from "../../utils/promptKeybinding";
import { ComposePinIcon, ComposeSendIcon } from "../shared/ComposeActionIcons";
import { PromptContent } from "../shared/PromptContent";
import { Button } from "../ui/Button";
import controls from "../ui/FormControls.module.css";
import s from "./ComposePanel.module.css";
import { composeSubmit } from "./composeSubmit";
import { useComposeImages } from "./useComposeImages";

const composeTheme = EditorView.theme(
	{
		"&": {
			width: "100%",
			height: "auto",
			fontSize: "13px",
			background: "var(--bg-primary)",
		},
		".cm-scroller": {
			fontFamily: "var(--font-mono)",
			minHeight: "inherit",
			maxHeight: "inherit",
			overflow: "auto",
		},
		".cm-content": {
			caretColor: "var(--accent)",
			padding: "8px 12px",
		},
		".cm-cursor, .cm-dropCursor": {
			borderLeftColor: "var(--accent)",
		},
		"&.cm-focused .cm-selectionBackground, .cm-selectionBackground, .cm-content ::selection": {
			backgroundColor: "rgba(122, 162, 247, 0.2)",
		},
		".cm-activeLine": {
			backgroundColor: "transparent",
		},
		"&.cm-focused": {
			outline: "none",
		},
	},
	{ dark: true },
);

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

/** Who parked a queue entry, for the entries that are not the operator's own. */
const QUEUE_KIND_LABEL: Record<QueuedCommand["kind"], string> = {
	user_command: "",
	notice: "TUIC notice",
	initial_prompt: "child's initial prompt",
};

const queueItemLabel = (item: QueuedCommand) =>
	item.kind === "user_command" ? item.text : `${QUEUE_KIND_LABEL[item.kind]} — ${item.text}`;

const queueHoldLabel = (item: QueuedCommand) =>
	item.held_reason === "codex_verified_thread_unavailable"
		? "Held: automatic delivery to Codex is unavailable."
		: undefined;

const queueItemTitle = (item: QueuedCommand) =>
	item.kind === "user_command"
		? item.text
		: `${queueHoldLabel(item) ?? QUEUE_KIND_LABEL[item.kind]} (parked by TUICommander; removing it only skips the notice)\n\n${item.text}`;

export const ComposePanel: Component<ComposePanelProps> = (props) => {
	const { ref, editorView, createExtension } = createCodeMirror({
		onValueChange: (value) => props.onTextChange?.(value),
	});

	/** An unpinned panel is closed by the parent after a successful submit; a
	 *  pinned one stays. Successful cleanup also reaches the host draft when
	 *  this editor has unmounted. A
	 *  rejected submit keeps the text — the parent has already logged the error.
	 *  A pinned panel stays editable while the send runs, so only the submitted
	 *  document is removed: whatever the user typed after it is the next message.
	 *  A submit while another is in flight is dropped, so no text goes out twice. */
	let disposed = false;
	onCleanup(() => {
		disposed = true;
	});
	let inFlight = false;
	const submit = (handler: (text: string) => void | Promise<void>, text: string) => {
		if (inFlight) return;
		inFlight = true;
		const submitted = editorView()?.state.doc.toString() ?? "";
		const submittedDraft = draft();
		// The executor calls the handler synchronously and turns a throw into a
		// rejection, so the flag is always released.
		new Promise<void>((resolve) => resolve(handler(text)))
			.then(
				() => {
					const view = editorView();
					// The host's shared draft outlives this editor, including a switch
					// away and back while the request is pending.
					const doc = !disposed && view ? view.state.doc.toString() : props.initialText();
					// Editing the submitted text itself leaves no safe prefix to remove.
					let remaining = doc.startsWith(submitted) ? doc.slice(submitted.length).trimStart() : doc;
					if (!remaining && submittedDraft.parked()) {
						submittedDraft.restoreAfterSend();
						remaining = submittedDraft.text();
					}
					if (props.onSubmitted) {
						props.onSubmitted(remaining);
						return;
					}
					if (disposed || !props.pinned() || !view) return;
					if (doc !== remaining) {
						view.dispatch({ changes: { from: 0, to: doc.length, insert: remaining } });
					}
					view.focus();
				},
				() => {},
			)
			.finally(() => {
				inFlight = false;
			});
	};

	props.onInsertText?.((text) => {
		const view = editorView();
		if (!view) return false;
		view.dispatch(view.state.replaceSelection(text));
		view.focus();
		return true;
	});
	onCleanup(() => props.onInsertText?.(undefined));

	const draft = createMemo(() => (props.sessionId ? terminalPromptDraft(props.sessionId) : createPromptDraft()));
	createExtension(
		EditorView.domEventHandlers({
			keydown: (event, view) => {
				if (view.composing) return false;
				const action = promptKeyAction(event);
				if (!action || (event.key === "Enter" && event.shiftKey && event.ctrlKey)) return false;
				if (action === "newline") return insertNewline(view);
				if (action === "send") {
					const text = view.state.doc.toString().trim();
					if (text) submit(props.onSend, text);
					return true;
				}
				event.preventDefault();
				event.stopPropagation();
				if (event.repeat || inFlight) return true;
				const owner = draft();
				owner.set(view.state.doc.toString());
				owner.parkOrSwap();
				view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: owner.text() } });
				return true;
			},
		}),
	);
	createExtension(composeTheme);
	createExtension(EditorView.editorAttributes.of({ class: controls.autoGrow }));
	createExtension(drawSelection());
	createExtension(history());
	createExtension(EditorView.lineWrapping);
	const images = useComposeImages(editorView, props.isOpen);
	createExtension(images.extension);
	let fileInput: HTMLInputElement | undefined;
	createExtension(
		keymap.of([
			{
				key: "ArrowUp",
				run: (view) => {
					if (
						view.state.doc.length ||
						view.state.selection.main.from !== 0 ||
						!props.onRecallQueued ||
						props.queuedCount() === 0
					)
						return false;
					if (inFlight) return true;
					inFlight = true;
					void props
						.onRecallQueued()
						.then((text) => {
							if (text === null) return;
							const current = !disposed ? editorView() : undefined;
							const draft = current?.state.doc.toString() ?? props.initialText();
							const restored = draft ? `${text}\n\n${draft}` : text;
							if (current)
								current.dispatch({
									changes: { from: 0, to: current.state.doc.length, insert: restored },
									selection: { anchor: text.length },
								});
							else props.onTextChange?.(restored);
						})
						.finally(() => {
							inFlight = false;
						});
					return true;
				},
			},
			// Keep the queue chord distinct from both newline bindings.
			{
				key: "Shift-Ctrl-Enter",
				run: (view) => {
					const text = view.state.doc.toString().trim();
					if (text && props.canEnqueue()) submit(props.onEnqueue, text);
					return true;
				},
			},

			{
				key: "Escape",
				run: () => {
					props.onClose();
					return true;
				},
			},
			...defaultKeymap,
			...historyKeymap,
		]),
	);

	// Re-initialise content only when the panel opens — NOT on every keystroke.
	// Tracking initialText() here would re-run on every user keystroke (since
	// onTextChange feeds back into the same signal), causing a 2-RAF delay loop
	// that overwrites the current content with content from ~32ms ago (ghost text).
	createEffect(
		on(props.isOpen, (open) => {
			if (!open) return;
			let inner = 0;
			const outer = requestAnimationFrame(() => {
				inner = requestAnimationFrame(() => {
					const view = editorView();
					if (!view) return;
					// Read the shared draft when initialization runs: a pending submit
					// may have cleaned it since opening. RAF reads are not tracked.
					const initial = props.initialText();
					const current = view.state.doc.toString();
					if (current !== initial) {
						view.dispatch({
							changes: { from: 0, to: view.state.doc.length, insert: initial },
							selection: { anchor: initial.length },
						});
					}
					view.focus();
				});
			});
			// Closing (or unmounting) before the second frame lands would otherwise
			// dispatch into a destroyed view.
			onCleanup(() => {
				cancelAnimationFrame(outer);
				if (inner) cancelAnimationFrame(inner);
			});
		}),
	);

	createEffect(
		on(
			props.focusRequest,
			() => {
				editorView()?.focus();
			},
			{ defer: true },
		),
	);

	createEffect(
		on(
			() => props.textRequest?.(),
			() => {
				const view = editorView();
				if (!view) return;
				const text = props.initialText();
				view.dispatch({
					changes: { from: 0, to: view.state.doc.length, insert: text },
					selection: { anchor: text.length },
				});
				view.focus();
			},
			{ defer: true },
		),
	);

	// Pull the caret back when it wanders off — but not while pinned: a pinned
	// panel sits beside a terminal the user must be able to click into.
	createEffect(() => {
		if (!props.isOpen() || props.pinned()) return;
		const handleFocusOut = (e: FocusEvent) => {
			// Desktop CLI lets a terminal click collapse the overlay without closing the draft.
			if (props.reserveMinimum?.() && window.matchMedia("(min-width: 601px)").matches) return;
			const related = e.relatedTarget as Node | null;
			const panel = editorView()?.dom?.closest(`.${s.panel}`);
			if (related && panel?.contains(related)) return;
			// The user chose a terminal: its keys belong to the PTY, not to Compose.
			if (related instanceof Element && related.closest("[data-terminal-container]")) return;
			requestAnimationFrame(() => {
				if (props.isOpen()) editorView()?.focus();
			});
		};
		const cmDom = editorView()?.dom;
		cmDom?.addEventListener("focusout", handleFocusOut);
		onCleanup(() => cmDom?.removeEventListener("focusout", handleFocusOut));
	});

	// The badge count comes from the cheap lifecycle poll; the texts cost an IPC
	// round-trip, so they are fetched only while the list is expanded — and
	// re-fetched whenever the count moves under it (the queue drains on idle).
	const [queueOpen, setQueueOpen] = createSignal(false);
	const [queueItems, setQueueItems] = createSignal<QueuedCommand[]>([]);
	const [queueActionPending, setQueueActionPending] = createSignal(false);
	const [queueError, setQueueError] = createSignal<string | null>(null);
	async function actOnQueued(id: number, action: (id: number) => void | Promise<void>) {
		if (queueActionPending()) return;
		setQueueActionPending(true);
		setQueueError(null);
		try {
			await action(id);
		} catch (error) {
			if (!disposed) setQueueError(error instanceof Error ? error.message : String(error));
		} finally {
			try {
				const remaining = await props.onLoadQueue();
				if (!disposed) setQueueItems(remaining);
			} catch (error) {
				if (!disposed) setQueueError(error instanceof Error ? error.message : String(error));
			}
			if (!disposed) setQueueActionPending(false);
		}
	}

	createEffect(() => {
		if (!queueOpen()) return;
		const count = props.queuedCount();
		if (count === 0) {
			setQueueOpen(false);
			setQueueItems([]);
			return;
		}
		void props.onLoadQueue().then(setQueueItems);
	});

	createEffect(() => {
		if (!props.isOpen()) setQueueOpen(false);
	});

	const currentText = (): string => editorView()?.state.doc.toString().trim() ?? "";

	const handleSend = () => {
		const text = currentText();
		if (text) submit(props.onSend, text);
	};

	createExtension(composeSubmit.of(handleSend));

	const handleEnqueue = () => {
		const text = currentText();
		if (text && props.canEnqueue()) submit(props.onEnqueue, text);
	};

	return (
		<div
			class={cx(
				s.panel,
				props.isOpen() && s.panelOpen,
				props.pinned() && s.panelPinned,
				props.reserveMinimum?.() && s.panelMinimum,
			)}
			onMouseDown={(e) => e.stopPropagation()}
		>
			<div class={cx(s.body, props.reserveMinimum?.() && controls.autoGrowMinimum)}>
				<div class={s.bodyContents}>
					<div class={s.editor} data-compose-editor ref={ref} />
					<Show when={queueOpen() && props.queuedCount() > 0}>
						<div class={s.queueList}>
							<div class={s.queueListHeader}>
								<span>Queued inputs</span>
								<Button variant="ghost" class={s.queueClearAll} onClick={() => props.onClearQueue()}>
									Clear all
								</Button>
							</div>
							<For each={queueItems()}>
								{(item) => (
									<div class={s.queueItem}>
										<div class={s.queueItemText} title={queueItemTitle(item)}>
											<Show when={queueHoldLabel(item)}>{(label) => <span>{label()} </span>}</Show>
											<PromptContent text={queueItemLabel(item)} />
										</div>
										<div class={s.queueItemActions}>
											<Show when={item.send_now && props.onSteerQueued && (props.canSteerQueued?.() ?? true)}>
												<Button
													variant="ghost"
													size="compact"
													disabled={queueActionPending()}
													onClick={() => void actOnQueued(item.id, props.onSteerQueued!)}
													title="Send now: stop the current request"
													aria-label={`Steer: ${queueItemLabel(item)}`}
												>
													Steer
												</Button>
											</Show>
											<Button
												variant="ghost"
												size="compact"
												disabled={queueActionPending()}
												onClick={() => void actOnQueued(item.id, props.onRemoveQueued)}
												title="Cancel queued prompt"
												aria-label={`Cancel: ${queueItemLabel(item)}`}
											>
												Cancel
											</Button>
										</div>
									</div>
								)}
							</For>
						</div>
					</Show>
					<Show when={queueError()}>
						<div class={s.imageError} role="alert">
							{queueError()}
						</div>
					</Show>
					<Show when={images.error()}>
						<div class={s.imageError} role="alert">
							{images.error()}
						</div>
					</Show>
				</div>
			</div>
			<div class={s.statusBar}>
				{/* Same legend shape as the command palette footer. The bindings are
				    literal Control on every platform: CodeMirror's "Ctrl-" is not "Mod-". */}
				<div class={s.hints}>
					<span class={s.hint}>
						<kbd>↵</kbd> send
					</span>
					<span class={s.hint}>
						<kbd>⇧ ↵</kbd> newline
					</span>
					<Show when={props.canEnqueue()}>
						<span class={s.hint}>
							<kbd>⇧ ctrl ↵</kbd> queue
						</span>
					</Show>
					<span class={s.hint}>
						<kbd>esc</kbd> {props.pinned() ? "terminal" : "close"}
					</span>
				</div>
				<div class={s.actions}>
					<Show when={props.queuedCount() > 0}>
						<Button
							variant="ghost"
							class={cx(s.queueBadge, queueOpen() && s.queueBadgeOpen)}
							// WebKit does not focus a clicked button: without this the editor
							// blurs, the unfocused panel clips the list and the shortcut is dead.
							onMouseDown={(e) => e.preventDefault()}
							onClick={() => setQueueOpen(!queueOpen())}
							title="Review queued inputs"
							aria-expanded={queueOpen()}
						>
							{props.queuedCount()} queued
							<svg
								width="10"
								height="10"
								viewBox="0 0 16 16"
								fill="currentColor"
								aria-hidden="true"
								class={cx(s.queueChevron, queueOpen() && s.queueChevronOpen)}
							>
								<path d="M8 11L3 5h10z" />
							</svg>
						</Button>
					</Show>
					<Show when={!props.persistent?.()}>
						<Button
							variant="ghost"
							onClick={() => props.onTogglePin()}
							shape="icon"
							aria-label={props.pinned() ? "Unpin from the terminal bottom" : "Pin to the terminal bottom"}
							title={props.pinned() ? "Unpin from the terminal bottom" : "Pin to the terminal bottom"}
							aria-pressed={props.pinned()}
						>
							<ComposePinIcon />
						</Button>
						<span class={s.divider} aria-hidden="true" />
					</Show>
					<Show when={props.canEnqueue()}>
						<Button
							variant="ghost"
							shape="icon"
							aria-label="Queue for the next idle moment (Shift+Ctrl+Enter)"
							class={s.queueButton}
							onClick={handleEnqueue}
							title="Queue for the next idle moment (Shift+Ctrl+Enter)"
						>
							<svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor">
								<path d="M2 3h12v2H2zM2 7h12v2H2zM2 11h8v2H2z" />
							</svg>
						</Button>
					</Show>
					<input
						ref={fileInput}
						type="file"
						accept={IMAGE_FILE_ACCEPT}
						multiple
						hidden
						aria-label="Choose images"
						onChange={(event) => {
							images.pick(Array.from(event.currentTarget.files ?? []));
							event.currentTarget.value = "";
						}}
					/>
					<Button
						variant="ghost"
						type="button"
						onClick={() => fileInput?.click()}
						shape="icon"
						title="Attach images"
						aria-label="Attach images"
					>
						<svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
							<path d="M16.5 3a4.5 4.5 0 0 1 3.18 7.68l-8.49 8.49a6 6 0 0 1-8.48-8.48l8.49-8.49 1.41 1.41-8.49 8.49a4 4 0 0 0 5.66 5.66l8.49-8.49a2.5 2.5 0 0 0-3.54-3.54l-8.49 8.49a1 1 0 0 0 1.42 1.42l7.78-7.78 1.41 1.41-7.78 7.78a3 3 0 0 1-4.24-4.24l8.49-8.49A4.49 4.49 0 0 1 16.5 3z" />
						</svg>
					</Button>
					<Button shape="icon" variant="primary" onClick={handleSend} title="Send (Enter)" aria-label="Send (Enter)">
						<ComposeSendIcon />
					</Button>
					<Show when={!props.persistent?.()}>
						<span class={s.divider} aria-hidden="true" />
						<Button
							variant="ghost"
							shape="icon"
							class={s.closeButton}
							onClick={() => props.onDismiss()}
							title="Close compose panel"
							aria-label="Close compose panel"
						>
							<svg width="10" height="10" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
								<path d="M4.3 3.3l8.4 8.4-1 1-8.4-8.4zM12.7 4.3l-8.4 8.4-1-1 8.4-8.4z" />
							</svg>
						</Button>
					</Show>
				</div>
			</div>
		</div>
	);
};
