import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { Prec } from "@codemirror/state";
import { EditorView, keymap, placeholder } from "@codemirror/view";
import { createCodeMirror, createEditorReadonly } from "solid-codemirror";
import {
	type Accessor,
	createEffect,
	createSignal,
	createUniqueId,
	For,
	type JSX,
	on,
	onCleanup,
	onMount,
	Show,
} from "solid-js";
import { MobileComposerMenu } from "../../mobile/components/MobileComposerMenu";
import { useKeyboardCorrection } from "../../mobile/useKeyboardCorrection";
import { trackPanelWidth } from "../../utils/trackPanelWidth";
import { composeSubmit } from "../ComposePanel/composeSubmit";
import { Button } from "../ui/Button";
import formControls from "../ui/FormControls.module.css";
import {
	ComposeAttachIcon,
	ComposeChevronIcon,
	ComposeCloseIcon,
	ComposeParkIcon,
	ComposePinIcon,
	ComposeQueueIcon,
	ComposeSendIcon,
	ComposeSteerIcon,
	ComposeStopIcon,
	MobileSendIcon,
} from "./ComposeActionIcons";
import s from "./ComposeControl.module.css";
import { type ComposeEditor, type ComposePort, createComposeControl } from "./composeControlLogic";
import type { ComposerHost } from "./composerHost";
import { PortableComposeInformation as ComposeInformation } from "./PortableComposeInformation";
import { PortablePromptContent as PromptContent } from "./PortablePromptContent";

export interface PortableComposeControlProps {
	host: ComposerHost;
	port: ComposePort;
	label: string;
	placeholder: string;
	class?: string;
	mobile?: boolean;
	/** Place host information in the phone action menu instead of a fixed row. */
	mobileInformation?: () => JSX.Element;
	ref?: (input: ComposeEditor) => void;
	/** Share the same pending, clearing and retry lifecycle with an external submit control. */
	onRegisterSubmit?: (submit: () => void) => void;
	focusRequest?: Accessor<unknown>;
	/** The terminal command bars do not dim the send button of an empty field. */
	litWhenEmpty?: boolean;
	/** Desktop conversation without a repository: the field and its commands share one line. */
	layout?: "row";
}

/** All chats use this editor, action bar and submission lifecycle. */
export function PortableComposeControl(props: PortableComposeControlProps) {
	const {
		t,
		useImages: useComposeImages,
		useDictation: useBrowserDictation,
		DictationButton: MobileDictationButton,
		createSendTrace: createMobileSendTrace,
		deferFocus: deferFocusBehindModal,
	} = props.host;
	const mobile = props.mobile ?? document.getElementById("mobile-app") !== null;
	const [input, setInput] = createSignal<ComposeEditor>();
	let replacing = false;
	const { ref, editorView, createExtension } = createCodeMirror({
		onValueChange: (value) => {
			if (!replacing) {
				dictation.cancel();
				control.setValue(value);
			}
		},
	});
	const control = createComposeControl(() => props.port, input, props.host.createDraft, mobile);
	onMount(() => props.onRegisterSubmit?.(() => void control.send()));
	createEditorReadonly(editorView, () => !!props.port.pending?.());
	createExtension(history());
	createExtension(placeholder(props.placeholder));
	createExtension(keymap.of([...defaultKeymap, ...historyKeymap]));
	createExtension(EditorView.lineWrapping);
	createExtension(composeSubmit.of(() => void control.send()));
	createExtension(
		Prec.highest(
			EditorView.domEventHandlers({
				keydown: (event, view) => {
					if (!view.composing) control.onKeyDown(event);
					return event.defaultPrevented;
				},
				paste: (event) => {
					dictation.cancel();
					if (input()) props.port.attachments?.paste?.(event, input()!);
					return event.defaultPrevented;
				},
			}),
		),
	);
	createEffect(() => {
		const view = editorView();
		if (!view) return;
		const editor: ComposeEditor = {
			view,
			get value() {
				return view.state.doc.toString();
			},
			set value(text) {
				if (text !== view.state.doc.toString()) {
					replacing = true;
					try {
						view.dispatch({
							changes: { from: 0, to: view.state.doc.length, insert: text },
							selection: { anchor: text.length },
						});
					} finally {
						replacing = false;
					}
				}
			},
			get selectionStart() {
				return view.state.selection.main.from;
			},
			get selectionEnd() {
				return view.state.selection.main.to;
			},
			get isConnected() {
				return view.dom.isConnected;
			},
			focus: () => {
				if (!deferFocusBehindModal(view.contentDOM)) view.focus();
			},
			cancelDictation: () => dictation.cancel(),
			setSelectionRange: (from, to) => view.dispatch({ selection: { anchor: from, head: to } }),
			setRangeText: (text, from, to) =>
				view.dispatch({ changes: { from, to, insert: text }, selection: { anchor: from + text.length } }),
		};
		setInput(editor);
		props.ref?.(editor);
	});
	createEffect(() => {
		const view = editorView();
		const value = control.value();
		if (view && value !== view.state.doc.toString()) {
			replacing = true;
			try {
				view.dispatch({
					changes: { from: 0, to: view.state.doc.length, insert: value },
					selection: { anchor: value.length },
				});
			} finally {
				replacing = false;
			}
		}
	});
	const images = useComposeImages(editorView, () => props.port.attachments?.imageTags === true);
	createExtension(images.extension);
	const keyboardCorrection = useKeyboardCorrection();
	const menuId = createUniqueId();
	const dictation = useBrowserDictation({
		sessionId: () => props.port.dictation?.sessionId() ?? null,
		enabled: mobile === true,
		blocked: () => control.blocked() || !!props.port.dictation?.blocked?.(),
		onRecording: (active) => props.port.dictation?.onRecording?.(active),
		getDraft: control.value,
		getSelection: () => ({
			start: input()?.selectionStart ?? control.value().length,
			end: input()?.selectionEnd ?? control.value().length,
		}),
		setDraft: control.setValue,
	});
	createEffect(
		on(
			() => props.port.identity?.(),
			() => dictation.cancel(),
		),
	);
	createEffect(() => {
		if (!props.port.focus?.requested()) return;
		const editor = input();
		queueMicrotask(() => {
			if (!editor?.isConnected || !props.port.focus?.requested()) return;
			editor.focus();
			editor.setSelectionRange(editor.value.length, editor.value.length);
			props.port.focus.consume();
		});
	});
	createEffect(() => {
		props.focusRequest?.();
		if (props.focusRequest) input()?.focus();
	});
	const attach = (files: File[]) => {
		const node = input();
		if (!node || !props.port.attachments || control.blocked()) return;
		void Promise.resolve(
			props.port.attachments.imageTags ? images.pick(files) : props.port.attachments.pick(files, node),
		).catch((cause) => control.setError(String(cause)));
	};
	createExtension(
		EditorView.contentAttributes.of({
			role: "textbox",
			"aria-multiline": "true",
			"aria-label": props.label,
			"data-placeholder": props.placeholder,
			autocorrect: mobile && keyboardCorrection.enabled() ? "on" : "off",
			spellcheck: mobile && keyboardCorrection.enabled() ? "true" : "false",
		}),
	);
	const [queueMenu, setQueueMenu] = createSignal(false);
	let pressTimer: ReturnType<typeof setTimeout> | undefined;
	let held = false;
	let sendButton: HTMLButtonElement | undefined;
	const sendTrace = createMobileSendTrace(
		() => sendButton,
		() => ({ held, pressTimer: pressTimer !== undefined }),
	);
	const cancelPress = () => {
		clearTimeout(pressTimer);
		pressTimer = undefined;
	};
	onCleanup(cancelPress);
	const startPress = (event: PointerEvent) => {
		held = false;
		if (!mobile || event.button !== 0 || control.blocked() || !props.port.queue?.enabled()) return;
		cancelPress();
		pressTimer = setTimeout(() => {
			held = true;
			setQueueMenu(true);
			sendTrace.record("queue-open");
		}, 500);
	};
	let picker: HTMLInputElement | undefined;
	/**
	 * Desktop layout. `card` (a host with a repository): commands beside the field, information around it.
	 * `row` (a conversation without a repository): the line of the card, with the queue count below it.
	 * `bar` (the terminal panel): full-width field above one bar of key hints and icons.
	 */
	const layout = mobile ? undefined : props.port.panel ? "bar" : props.port.repository ? "card" : props.layout;
	const inline = layout === "card" || layout === "row";
	const queueCount = () => props.port.queue?.count?.() ?? 0;
	let root!: HTMLDivElement;
	const [width, setWidth] = createSignal(0);
	onMount(() => {
		if (layout === "card") onCleanup(trackPanelWidth(root, setWidth));
	});
	/** With every command beside it, the field of a narrower card would get less than half of the card. */
	const narrow = () =>
		layout === "card" &&
		width() > 0 &&
		width() < 520 &&
		(!!props.port.stop?.active() || !!props.port.steer?.active() || queueCount() > 0);
	const sendLabel = () => props.port.sendLabel?.() ?? t("preview.send", "Send");
	const park = () => {
		dictation.cancel();
		control.park();
	};
	const filePicker = () => (
		<input
			type="file"
			ref={picker}
			accept={props.port.attachments?.accept}
			multiple
			hidden
			aria-label="Choose attachments"
			onChange={(event) => {
				attach(Array.from(event.currentTarget.files ?? []));
				event.currentTarget.value = "";
			}}
		/>
	);
	const attachIconButton = (label: string) => (
		<>
			{filePicker()}
			<Button
				type="button"
				variant="ghost"
				shape="icon"
				class={s.quietIcon}
				aria-label={label}
				title={label}
				disabled={control.blocked()}
				onClick={() => picker?.click()}
			>
				<ComposeAttachIcon />
			</Button>
		</>
	);
	const queuedToggle = () => (
		<Show when={props.port.queue?.list && queueCount() > 0}>
			<Button
				type="button"
				variant="ghost"
				class={s.queued}
				title="Review queued inputs"
				aria-expanded={control.queueOpen()}
				onMouseDown={(event) => {
					// WebKit does not focus a clicked button; a blurred terminal panel clips the open list.
					if (layout === "bar") event.preventDefault();
				}}
				onClick={() => control.setQueueOpen(!control.queueOpen())}
			>
				{queueCount()} queued
				<ComposeChevronIcon />
			</Button>
		</Show>
	);
	const steerButton = () => (
		<Show when={props.port.steer?.active()}>
			<Button
				type="button"
				variant="ghost"
				shape="icon"
				class={s.quietIcon}
				aria-label="Steer"
				title="Steer"
				disabled={control.blocked() || !control.hasContent() || props.port.steer?.blocked?.()}
				onClick={() => void control.steer()}
			>
				<ComposeSteerIcon />
			</Button>
		</Show>
	);
	const stopButton = () => (
		<Show when={props.port.stop?.active()}>
			<Button
				type="button"
				variant="danger"
				shape="icon"
				aria-label="Stop"
				title="Stop"
				onClick={() => void props.port.stop?.run()}
			>
				<ComposeStopIcon />
			</Button>
		</Show>
	);
	const pinButton = () => (
		<Button
			type="button"
			variant="ghost"
			shape="icon"
			aria-pressed={props.port.panel?.pinned()}
			aria-label={props.port.panel?.pinned() ? "Unpin from the terminal bottom" : "Pin to the terminal bottom"}
			onClick={() => props.port.panel?.toggle()}
		>
			<ComposePinIcon />
		</Button>
	);
	const sendButtonView = () => (
		<Button
			type="button"
			variant="primary"
			shape="icon"
			circular={mobile}
			class={s.send}
			disabled={control.blocked() || (!control.hasContent() && !props.litWhenEmpty)}
			ref={sendButton}
			onPointerDown={(event) => {
				startPress(event);
				sendTrace.start(event);
			}}
			onPointerMove={(event) => sendTrace.record("pointermove", event)}
			onPointerUp={(event) => {
				cancelPress();
				sendTrace.record("pointerup", event);
			}}
			onPointerLeave={(event) => {
				cancelPress();
				sendTrace.record("pointerleave", event);
			}}
			onPointerCancel={(event) => {
				cancelPress();
				held = true;
				sendTrace.record("pointercancel", event);
			}}
			onTouchStart={(event) => sendTrace.record("touchstart", event)}
			onTouchMove={(event) => sendTrace.record("touchmove", event)}
			onTouchEnd={(event) => sendTrace.record("touchend", event)}
			onTouchCancel={(event) => sendTrace.record("touchcancel", event)}
			onContextMenu={(event) => {
				if (mobile) event.preventDefault();
			}}
			onClick={(event) => {
				sendTrace.record("click", event);
				if (held) {
					held = false;
					return;
				}
				setQueueMenu(false);
				dictation.cancel();
				sendTrace.record("send");
				void control.send();
			}}
			aria-label={sendLabel()}
			title={mobile ? undefined : layout === "bar" ? `${sendLabel()} (Enter)` : sendLabel()}
		>
			{mobile ? <MobileSendIcon /> : <ComposeSendIcon />}
		</Button>
	);
	const queueView = () => (
		<Show when={control.queueOpen() && props.port.queue?.list}>
			<div class={s.queue}>
				<div class={s.actions}>
					<strong>
						{t("compose.queuedInputs", "Queued inputs")}
						{mobile && ` · ${queueCount()}`}
					</strong>
					<Button
						type="button"
						variant="ghost"
						disabled={control.queuePending()}
						onClick={() => void control.queueAction(props.port.queue?.clear)}
					>
						{t("compose.clearAll", "Clear all")}
					</Button>
				</div>
				<For each={control.queueItems()}>
					{(item) => (
						<div class={s.queueItem}>
							<div>
								<Show when={item.held_reason}>
									<span>
										{item.held_reason === "question_changed"
											? t("compose.heldQuestionChanged", "Held: the agent asked a new question.")
											: t(
													"compose.heldVerifiedThread",
													"Held: automatic delivery is unavailable until the agent session is verified.",
												)}
									</span>
								</Show>
								<PromptContent
									host={props.host}
									text={
										item.kind === "user_command"
											? item.text
											: `${item.kind === "notice" ? "TUIC notice" : "child's initial prompt"} — ${item.text}`
									}
								/>
							</div>
							<div class={s.actions}>
								<Show when={item.send_now && props.port.queue?.steer && (props.port.queue?.canSteer?.() ?? true)}>
									<Button
										type="button"
										variant="ghost"
										disabled={control.queuePending()}
										onClick={() => void control.queueAction(() => props.port.queue!.steer!(item.id))}
									>
										Steer
									</Button>
								</Show>
								<Button
									type="button"
									variant="ghost"
									disabled={control.queuePending()}
									onClick={() => void control.queueAction(() => props.port.queue!.remove!(item.id))}
								>
									{t("common.cancel", "Cancel")}
								</Button>
							</div>
						</div>
					)}
				</For>
			</div>
		</Show>
	);
	const parkIconButton = (look?: string) => (
		<Button
			type="button"
			variant="ghost"
			shape="icon"
			class={look}
			aria-label={control.parkLabel()}
			title={`${control.parkLabel()} (Ctrl/Cmd+S)`}
			aria-pressed={!!control.draft().parked()}
			disabled={control.blocked() || (!control.draft().parked() && !control.hasContent())}
			onClick={park}
		>
			<ComposeParkIcon />
		</Button>
	);
	const secondaryCommands = () => (
		<>
			{layout === "row" ? parkIconButton(s.quietIcon) : queuedToggle()}
			<Show when={props.port.attachments}>{attachIconButton(t("compose.attach", "Attach"))}</Show>
			{steerButton()}
		</>
	);
	return (
		<div
			ref={root}
			class={`${s.control} ${mobile ? formControls.mobileCommand : ""} ${props.class ?? ""}`}
			data-compose-control
			data-mobile={mobile || undefined}
			data-layout={layout}
			data-inline={inline || undefined}
			data-overlay={props.port.panel?.reserveMinimum?.() || undefined}
		>
			<Show when={mobile}>
				{queueView()}
				<MobileComposerMenu
					disabled={control.blocked()}
					uploading={props.port.attachments?.pending?.()}
					information={props.mobileInformation}
					onAttach={props.port.attachments ? attach : undefined}
					onPark={control.park}
					parkLabel={control.parkLabel()}
					parkDisabled={!control.draft().parked() && !control.hasContent()}
					onQueue={props.port.queue?.enabled() ? control.enqueue : undefined}
					queueDisabled={!control.hasContent()}
					onStop={props.port.stop?.active() ? () => void props.port.stop?.run() : undefined}
					onSteer={props.port.steer?.active() ? () => void control.steer() : undefined}
					steerDisabled={!control.hasContent() || props.port.steer?.blocked?.()}
					onCommands={
						props.port.commands
							? () => {
									control.setValue(control.value() + "/");
									input()?.focus();
								}
							: undefined
					}
					queueOnly={queueMenu()}
					onClose={() => {
						setQueueMenu(false);
						props.port.context?.setOpen(false);
					}}
				/>
			</Show>
			<Show when={layout === "card"}>
				<div class={s.header}>
					<ComposeInformation host={props.host} port={props.port} part="repository" />
					{parkIconButton(s.park)}
				</div>
			</Show>
			<div class={s.editorBody}>
				<div class={s.editorContents}>
					<Show when={control.matchingCommands().length}>
						<div id={menuId} class={s.commands} role="listbox" aria-label="Slash commands">
							<For each={control.matchingCommands()}>
								{(command, index) => (
									<button
										type="button"
										data-control-layout="row"
										class={s.command}
										role="option"
										id={`${menuId}-${index()}`}
										aria-selected={index() === control.commandIndex()}
										onClick={() => control.chooseCommand(command)}
									>
										<strong>/{command.name}</strong>
										<span>{command.description}</span>
										<Show when={command.input?.hint}>
											<code>{command.input?.hint}</code>
										</Show>
										<Show when={command.unavailable}>
											<span>{command.unavailable}</span>
										</Show>
									</button>
								)}
							</For>
						</div>
					</Show>
					<Show when={props.port.attachments?.items?.().length}>
						<div class={s.attachments}>
							<For each={props.port.attachments?.items?.()}>
								{(item) => (
									<div class={s.attachment}>
										<Show when={item.src} fallback={<span>{item.name}</span>}>
											{(src) => <img src={src()} alt={item.name} />}
										</Show>
										<Button
											type="button"
											variant="ghost"
											shape="icon"
											aria-label={`Remove ${item.name}`}
											onClick={item.remove}
										>
											<svg width="12" height="12" viewBox="0 0 12 12" fill="currentColor">
												<path d="m2 3 1-1 3 3 3-3 1 1-3 3 3 3-1 1-3-3-3 3-1-1 3-3z" />
											</svg>
										</Button>
									</div>
								)}
							</For>
						</div>
					</Show>
					<div class={s.fieldRow}>
						<div class={s.field}>
							<div class={s.editor} data-compose-editor ref={ref} />
							<MobileDictationButton dictation={dictation} disabled={control.blocked()} />
						</div>
						<Show when={inline}>
							<div class={s.inlineActions}>
								<Show when={!narrow()}>{secondaryCommands()}</Show>
								{stopButton()}
								{sendButtonView()}
							</div>
						</Show>
					</div>
					<Show when={images.error()}>
						{(error) => (
							<p class={s.error} role="alert">
								{error()}
							</p>
						)}
					</Show>
					<Show when={!mobile}>{queueView()}</Show>
					<Show when={props.port.notice?.()}>{(notice) => <p role="status">{notice()}</p>}</Show>
					<Show when={props.port.storageError?.()}>
						<p class={s.error} role="alert">
							Browser storage is unavailable; reload may lose it.
						</p>
					</Show>
					<Show when={control.error()}>
						{(error) => (
							<p class={s.error} role="alert">
								{error()}
							</p>
						)}
					</Show>
				</div>
			</div>
			<Show when={layout === "row"}>
				<div class={s.queueLine}>{queuedToggle()}</div>
			</Show>
			<Show when={layout === "bar"}>
				<div class={s.bar}>
					<div class={s.legend}>
						<span>
							<kbd>↵</kbd> send
						</span>
						<span>
							<kbd>⇧ ↵</kbd> newline
						</span>
						<Show when={props.port.queue?.enabled()}>
							<span>
								<kbd>⇧ ctrl ↵</kbd> queue
							</span>
						</Show>
						<span>
							<kbd>esc</kbd> {props.port.panel?.pinned() ? "terminal" : "close"}
						</span>
					</div>
					<div class={s.barActions}>
						{queuedToggle()}
						<Show when={!props.port.panel?.persistent?.()}>
							{pinButton()}
							<span class={s.divider} aria-hidden="true" />
						</Show>
						<Show when={props.port.queue?.enabled()}>
							<Button
								type="button"
								variant="ghost"
								shape="icon"
								class={s.quiet}
								aria-label="Queue for the next idle moment (Shift+Ctrl+Enter)"
								title="Queue for the next idle moment (Shift+Ctrl+Enter)"
								disabled={control.blocked()}
								onClick={control.enqueue}
							>
								<ComposeQueueIcon />
							</Button>
						</Show>
						{attachIconButton("Attach images")}
						{sendButtonView()}
						<Show when={!props.port.panel?.persistent?.()}>
							<span class={s.divider} aria-hidden="true" />
							<Button
								type="button"
								variant="ghost"
								shape="icon"
								class={s.quiet}
								aria-label="Close compose panel"
								title="Close compose panel"
								onClick={() => props.port.panel?.dismiss()}
							>
								<ComposeCloseIcon />
							</Button>
						</Show>
					</div>
				</div>
			</Show>
			<Show when={mobile}>{sendButtonView()}</Show>
			<Show when={!props.mobileInformation || !mobile}>
				<ComposeInformation host={props.host} port={props.port} part={layout === "card" ? "meta" : undefined}>
					<Show when={narrow()}>
						<div class={s.metaCommands}>{secondaryCommands()}</div>
					</Show>
				</ComposeInformation>
			</Show>
		</div>
	);
}
