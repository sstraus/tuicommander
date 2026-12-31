import { createEffect, createSignal, For, onCleanup, Show } from "solid-js";
import { getCtrlEnterSequence } from "../../agents";
import { Button } from "../../components/ui";
import { appLogger } from "../../stores/appLogger";
import { toastsStore } from "../../stores/toasts";
import { HttpRpcError, rpc } from "../../transport";
import { CHOICE_CHANGED } from "../../utils/sendNativeChoice";
import type { ChoicePrompt } from "../useSessions";
import { createDialogGuard } from "../utils/dialogGuard";
import { retryWrite } from "../utils/retryWrite";
import type { ComposerInputKey } from "./syncGuards";
import styles from "./TerminalKeybar.module.css";

interface TerminalKeybarProps {
	sessionId: string;
	agentType?: string | null;
	awaitingInput?: boolean;
	choicePromptOpen?: boolean;
	/** The open dialog takes a text, so Yes and No do not answer it. */
	takesText?: boolean;
	/** The open choice dialog, which takes the keys. */
	choicePrompt?: ChoicePrompt;
	sessionExists?: boolean;
	onCommandWidgetOpen?: () => void;
	/** Insert "/" at the composer selection through its normal input path. */
	onSlashRequest?: () => void;
	/** Request completion/history through the local composer's input ownership. */
	onInputKeyRequest?: (key: ComposerInputKey) => void;
	/** True when the local composer consumed this submission. Native dialogs and shells return false. */
	onSubmitRequest?: (intent?: "ctrl") => boolean;
}

interface KeyDef {
	label: string;
	seq: string;
	danger?: boolean;
}

const STANDARD_KEYS: KeyDef[] = [
	{ label: "Tab", seq: "\t" },
	{ label: "Esc", seq: "\x1b" },
	{ label: "\u2191", seq: "\x1b[A" },
	{ label: "\u2193", seq: "\x1b[B" },
	{ label: "\u2190", seq: "\x1b[D" },
	{ label: "\u2192", seq: "\x1b[C" },
	{ label: "\u21B5", seq: "\r" },
];

/** Enter and Ctrl+Enter confirm the selected option. */
const CONFIRM_KEYS = ["\r", "\x1b[13;5u"];

const CONTROL_KEYS: KeyDef[] = [
	{ label: "Ctrl+C", seq: "\x03", danger: true },
	{ label: "Ctrl+B", seq: "\x02" },
	{ label: "Ctrl+D", seq: "\x04", danger: true },
	{ label: "Ctrl+Enter", seq: "\x1b[13;5u" },
];

const ANSWER_KEYS = [
	{ label: "Yes", yes: true },
	{ label: "No", yes: false },
];

export function TerminalKeybar(props: TerminalKeybarProps) {
	const [sending, setSending] = createSignal(false);
	const [ctrlOpen, setCtrlOpen] = createSignal(false);
	const dialog = createDialogGuard(() => props.choicePrompt);
	/** A key that was pressed for one dialog must not answer the next one. The other
	 *  keys always pass: a person can always move and stop. */
	function refuseStalePress(seq: string) {
		if (!dialog.stale() || !CONFIRM_KEYS.includes(seq)) return false;
		toastsStore.add("Reply not sent", CHOICE_CHANGED, "error", true);
		return true;
	}
	let ctrlButton: HTMLButtonElement | undefined;
	let ctrlMenu: HTMLDivElement | undefined;

	createEffect(() => {
		if (!ctrlOpen()) return;
		const dismiss = (event: MouseEvent) => {
			if (!ctrlButton?.contains(event.target as Node) && !ctrlMenu?.contains(event.target as Node)) setCtrlOpen(false);
		};
		const dismissOnEscape = (event: KeyboardEvent) => {
			if (event.key === "Escape") {
				event.preventDefault();
				setCtrlOpen(false);
			}
		};
		document.addEventListener("click", dismiss);
		document.addEventListener("keydown", dismissOnEscape);
		onCleanup(() => {
			document.removeEventListener("click", dismiss);
			document.removeEventListener("keydown", dismissOnEscape);
		});
	});
	createEffect(() => {
		if (props.sessionExists === false) setCtrlOpen(false);
	});

	/** The host reads the live screen and confirms the row that means the answer.
	 *  Not retried: a lost response can follow an answer that was given. */
	async function answer(yes: boolean) {
		if (props.sessionExists === false) return;
		setSending(true);
		try {
			await rpc("answer_yes_no", { sessionId: props.sessionId, yes });
		} catch (err) {
			const msg = err instanceof HttpRpcError ? err.detail : err instanceof Error ? err.message : String(err);
			appLogger.warn("terminal", `Yes/No answer not sent: ${msg}`);
			toastsStore.add("Reply not sent", msg, "error", true);
		} finally {
			setSending(false);
		}
	}

	async function send(seq: string) {
		if (props.sessionExists === false) return;
		const label = seq.length <= 3 ? JSON.stringify(seq) : `${seq.length}b`;
		appLogger.debug("terminal", `TerminalKeybar send: ${label} to ${props.sessionId}`);
		setSending(true);
		try {
			await retryWrite(() => rpc("write_pty", { sessionId: props.sessionId, data: seq }));
		} catch (err) {
			const msg = err instanceof Error ? err.message : String(err);
			appLogger.error("network", `Key send failed after retries: ${msg}`);
			toastsStore.add("Send failed", `Could not send key: ${msg}`, "error", true);
		} finally {
			setSending(false);
		}
	}

	function submitDraft(intent?: "ctrl") {
		if (props.choicePrompt || (props.awaitingInput && !props.takesText)) return false;
		return props.onSubmitRequest?.(intent) ?? false;
	}

	function handleSlash() {
		if (props.sessionExists === false) return;
		props.onSlashRequest?.();
	}

	return (
		<div class={styles.root} onPointerDown={dialog.press}>
			<Show when={ctrlOpen()}>
				<div ref={ctrlMenu} class={styles.ctrlMenu} role="menu" aria-label="Control keys">
					<For each={CONTROL_KEYS}>
						{(k) => (
							<Button
								geometry="stretch"
								role="menuitem"
								class={styles.key}
								classList={{ [styles.danger]: !!k.danger }}
								disabled={sending() || props.sessionExists === false}
								onMouseDown={(event) => event.preventDefault()}
								onClick={() => {
									setCtrlOpen(false);
									if (refuseStalePress(k.seq)) return;
									if (k.label === "Ctrl+Enter" && submitDraft("ctrl")) return;
									void send(k.label === "Ctrl+Enter" ? getCtrlEnterSequence(props.agentType) : k.seq);
								}}
							>
								{k.label}
							</Button>
						)}
					</For>
				</div>
			</Show>
			<div class={styles.bar}>
				<Show when={props.awaitingInput && !props.choicePromptOpen && !props.takesText}>
					<For each={ANSWER_KEYS}>
						{(k) => (
							<Button
								geometry="stretch"
								data-ready="true"
								data-mobile-native-click
								class={`${styles.key} ${styles.confirm}`}
								classList={{ [styles.sending]: sending() }}
								disabled={sending() || props.sessionExists === false}
								onClick={() => answer(k.yes)}
							>
								{k.label}
							</Button>
						)}
					</For>
					<div class={styles.divider} />
				</Show>
				<Button
					geometry="stretch"
					data-ready="true"
					class={`${styles.key} ${styles.accent}`}
					disabled={props.sessionExists === false}
					onClick={handleSlash}
				>
					/
				</Button>
				<Button
					geometry="stretch"
					class={styles.key}
					ref={ctrlButton}
					aria-haspopup="menu"
					aria-expanded={ctrlOpen()}
					disabled={props.sessionExists === false}
					onMouseDown={(event) => event.preventDefault()}
					onClick={() => setCtrlOpen(!ctrlOpen())}
				>
					Ctrl
				</Button>
				<For each={STANDARD_KEYS}>
					{(k) => (
						<Button
							geometry="stretch"
							class={styles.key}
							classList={{ [styles.danger]: !!k.danger }}
							disabled={props.sessionExists === false}
							onClick={() => {
								if (refuseStalePress(k.seq)) return;
								if (k.seq === "\r" && submitDraft()) return;
								const key =
									k.seq === "\t" ? "Tab" : k.seq === "\x1b[A" ? "ArrowUp" : k.seq === "\x1b[B" ? "ArrowDown" : null;
								if (key && props.onInputKeyRequest) props.onInputKeyRequest(key);
								else void send(k.seq);
							}}
						>
							{k.label}
						</Button>
					)}
				</For>
			</div>
		</div>
	);
}
