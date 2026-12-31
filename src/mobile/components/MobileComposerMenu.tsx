import { createEffect, createMemo, createSignal, type JSX, on, onCleanup, Show } from "solid-js";
import { ComposeStopIcon } from "../../components/shared/ComposeActionIcons";
import { Button } from "../../components/ui/Button";
import s from "./MobileComposerMenu.module.css";

/** Both mobile composers share pickers, action order, touch targets and dismissal. */
export function MobileComposerMenu(props: {
	disabled?: boolean;
	uploading?: boolean;
	/** Built again for each opening, so that its rows show what is available then. */
	information?: () => JSX.Element;
	onAttach?: (files: File[]) => void;
	onPark?: () => void;
	parkLabel?: string;
	parkDisabled?: boolean;
	onQueue?: () => void;
	/** Present only while a turn runs; it keeps the menu available when the draft is blocked. */
	onStop?: () => void;
	onSteer?: () => void;
	steerDisabled?: boolean;
	queueDisabled?: boolean;
	queueLabel?: string;
	onCommands?: () => void;
	/** Keep the terminal's established Send long-press shortcut. */
	queueOnly?: boolean;
	onClose?: () => void;
}) {
	const [expanded, setExpanded] = createSignal(false);
	const open = () => expanded() || !!props.queueOnly;
	// Row membership belongs to this opening, not to the next session-state tick.
	// Live capabilities still disable rows and supply the handler used by a click.
	const actions = createMemo(
		on(open, (opened) =>
			opened
				? {
						attach: !!props.onAttach,
						park: !!props.onPark,
						queue: !!props.onQueue,
						stop: !!props.onStop,
						steer: !!props.onSteer,
						commands: !!props.onCommands,
						information: props.information?.(),
						queueOnly: !!props.queueOnly,
					}
				: undefined,
		),
	);
	let root: HTMLDivElement | undefined;
	let trigger: HTMLButtonElement | undefined;
	let fileInput: HTMLInputElement | undefined;
	let cameraInput: HTMLInputElement | undefined;
	const close = () => {
		setExpanded(false);
		props.onClose?.();
	};
	const select = (action: (() => void) | undefined) => {
		close();
		action?.();
	};
	createEffect(() => {
		if (!open()) return;
		const outside = (event: PointerEvent) => {
			if (event.target instanceof Node && !root?.contains(event.target)) close();
		};
		const onEscape = (event: KeyboardEvent) => {
			if (event.key !== "Escape") return;
			event.preventDefault();
			event.stopPropagation();
			close();
			trigger?.focus();
		};
		document.addEventListener("pointerdown", outside, true);
		document.addEventListener("keydown", onEscape, true);
		onCleanup(() => {
			document.removeEventListener("pointerdown", outside, true);
			document.removeEventListener("keydown", onEscape, true);
		});
	});
	const pick = (event: Event & { currentTarget: HTMLInputElement }) => {
		const files = Array.from(event.currentTarget.files ?? []);
		event.currentTarget.value = "";
		if (files.length && !props.disabled && !props.uploading) props.onAttach?.(files);
	};
	return (
		<div ref={root} class={s.root}>
			<Show when={props.onAttach}>
				<input
					ref={fileInput}
					type="file"
					accept="image/*,application/pdf,text/*"
					aria-label="Choose attachment"
					multiple
					hidden
					onChange={pick}
				/>
				<input
					ref={cameraInput}
					type="file"
					accept="image/*"
					capture="environment"
					aria-label="Take photo"
					hidden
					onChange={pick}
				/>
			</Show>
			<Button
				shape="icon"
				variant="ghost"
				ref={trigger}
				type="button"
				class={s.trigger}
				aria-label="More composer actions"
				aria-haspopup="menu"
				aria-expanded={open()}
				title={props.onStop ? "Agent working" : undefined}
				disabled={props.disabled && !props.onStop}
				onClick={() => (open() ? close() : setExpanded(true))}
			>
				<svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
					<path d="M11 4h2v7h7v2h-7v7h-2v-7H4v-2h7z" />
				</svg>
				<Show when={props.onStop}>
					<span class={s.workingDot} aria-hidden="true" />
				</Show>
			</Button>
			<Show when={open()}>
				<div
					class={s.menu}
					classList={{ [s.withInformation]: !!actions()?.information && !actions()?.queueOnly }}
					role="menu"
					aria-label="Composer actions"
				>
					<Show when={!actions()?.queueOnly && actions()?.stop}>
						<div class={s.stop}>
							<Button
								variant="ghost"
								type="button"
								class={s.action}
								role="menuitem"
								disabled={!props.onStop}
								onClick={() => select(props.onStop)}
							>
								<ComposeStopIcon />
								Stop
							</Button>
						</div>
					</Show>
					<Show when={!actions()?.queueOnly}>
						<Show when={actions()?.attach}>
							<Button
								variant="ghost"
								type="button"
								class={s.action}
								role="menuitem"
								disabled={!props.onAttach || props.disabled || props.uploading}
								onClick={() => select(() => fileInput?.click())}
							>
								Attach file
							</Button>
							<Button
								variant="ghost"
								type="button"
								class={s.action}
								role="menuitem"
								disabled={!props.onAttach || props.disabled || props.uploading}
								onClick={() => select(() => cameraInput?.click())}
							>
								Take photo
							</Button>
						</Show>
						<Show when={actions()?.park}>
							<Button
								variant="ghost"
								type="button"
								class={s.action}
								role="menuitem"
								disabled={!props.onPark || props.disabled || props.uploading || props.parkDisabled}
								onClick={() => select(props.onPark)}
							>
								{props.parkLabel ?? "Park draft"}
							</Button>
						</Show>
					</Show>
					<Show when={actions()?.queue}>
						<Button
							variant="ghost"
							type="button"
							class={s.action}
							role="menuitem"
							disabled={!props.onQueue || props.disabled || props.uploading || props.queueDisabled}
							onClick={() => select(props.onQueue)}
						>
							{props.queueLabel ?? "Queue"}
						</Button>
					</Show>
					<Show when={!actions()?.queueOnly && actions()?.steer}>
						<Button
							variant="ghost"
							type="button"
							class={s.action}
							role="menuitem"
							disabled={!props.onSteer || props.disabled || props.steerDisabled}
							onClick={() => select(props.onSteer)}
						>
							Steer
						</Button>
					</Show>
					<Show when={!actions()?.queueOnly && actions()?.commands}>
						<Button
							variant="ghost"
							type="button"
							class={s.action}
							role="menuitem"
							disabled={!props.onCommands || props.disabled || props.uploading}
							onClick={() => select(props.onCommands)}
						>
							Commands (/)
						</Button>
					</Show>
					<Show when={!actions()?.queueOnly && actions()?.information}>
						<div
							class={s.information}
							role="group"
							aria-label="Message information"
							onClick={(event) => {
								if (event.target instanceof Element && event.target.closest("button")) close();
							}}
						>
							{actions()?.information}
						</div>
					</Show>
				</div>
			</Show>
		</div>
	);
}
