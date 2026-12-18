import { createEffect, createMemo, createSignal, on, onCleanup, onMount, Show } from "solid-js";
import { Button } from "../../components/ui";
import { uploadAttachment } from "../../services/uploadAttachment";
import { appLogger } from "../../stores/appLogger";
import { chatViewStore } from "../../stores/chatView";
import { terminalPromptDraft } from "../../stores/terminalPromptDraft";
import { toastsStore } from "../../stores/toasts";
import { HttpRpcError, rpc } from "../../transport";
import { spacedUrlPaste } from "../../utils/pastedUrl";
import { promptKeyAction } from "../../utils/promptKeybinding";
import { randomUuid } from "../../utils/randomId";
import { agentInputPayload, sendCommand, waitForAgentEnterGap } from "../../utils/sendCommand";
import { sendNativeChoice } from "../../utils/sendNativeChoice";
import { useBrowserDictation } from "../useBrowserDictation";
import { useKeyboardCorrection } from "../useKeyboardCorrection";
import type { ChoicePrompt, SlashMenuItem } from "../useSessions";
import { loadDictationPartial, saveDictationPartial } from "../utils/dictationPartial";
import { retryWrite } from "../utils/retryWrite";
import { ChoicePromptOverlay } from "./ChoicePromptOverlay";
import styles from "./CommandInput.module.css";
import { MobileComposerMenu } from "./MobileComposerMenu";
import { MobileDictationButton } from "./MobileDictationButton";
import { createMobileSendTrace } from "./mobileSendTrace";
import { SlashMenuOverlay } from "./SlashMenuOverlay";
import { type ComposerInputKey, computeInputDelta, isPostSendGuardActive, isSupersetEcho } from "./syncGuards";

interface CommandInputProps {
	/** Chat drafts stay local so a busy Send belongs to the host FIFO. */
	chatMode?: boolean;
	busy?: boolean;
	/** Refresh the server-owned FIFO after an accepted enqueue. */
	onQueued?: (sessionId: string) => void;
	sessionId: string;
	serverVoiceRecording?: boolean;
	onBrowserDictating?: (recording: boolean) => void;
	/** Reveal the native answer controls after an authoritative composer refusal. */
	onSelectionRequired?: (sessionId: string) => void;
	/** When set, prefills the textarea and focuses it. Seq counter ensures re-fire on same text. */
	prefillValue?: { text: string; seq: number };
	/** Current PTY input line text (synced from terminal prompt via WebSocket). */
	ptyInputLine?: string | null;
	/** Detected agent type (e.g. "claude", "codex"). */
	agentType?: string | null;
	/** Slash menu items from session state (populated by backend parser). */
	slashItems?: SlashMenuItem[];
	/** Active numbered choice dialog parsed from agent output. */
	choicePrompt?: ChoicePrompt;
	/** Native free-text question, opened explicitly by the user. */
	questionText?: string;
	/** The Codex question panel has been opened with Shift+Left in this view. */
	codexQuestionOpen?: boolean;
	/** Managed agent waiting for a free-text answer. */
	managedSession?: boolean;
	awaitingInput?: boolean;
	sessionExists?: boolean;
	/** Registers character insertion through the same path as composer typing. */
	onRegisterInsertText?: (fn: (text: string) => void) => void;
	/** Routes keybar completion/history through the composer input request. */
	onRegisterInputKey?: (fn: (key: ComposerInputKey) => void) => void;
}

export function CommandInput(props: CommandInputProps) {
	const keyboardCorrection = useKeyboardCorrection();
	const promptDraft = createMemo(() => terminalPromptDraft(props.sessionId));
	// Offer a restored typed or dictated draft without writing on mount. The PTY may
	// have changed while this client was away; reconcile it on the first explicit edit/send.
	const restoredPartial = loadDictationPartial(props.sessionId);
	const [value, setValue] = createSignal(restoredPartial);
	const [submitting, setSubmitting] = createSignal(false);
	const [queueMenu, setQueueMenu] = createSignal(false);
	let pressTimer: ReturnType<typeof setTimeout> | undefined;
	let held = false;
	let sendButton: HTMLButtonElement | undefined;
	const sendTrace = createMobileSendTrace(
		() => sendButton,
		() => ({ held, pressTimer: pressTimer !== undefined }),
	);
	function cancelPress() {
		clearTimeout(pressTimer);
		pressTimer = undefined;
	}
	onCleanup(cancelPress);
	function startPress(event: PointerEvent) {
		if (event.button !== 0 || submitting() || uploading()) return;
		cancelPress();
		held = false;
		pressTimer = setTimeout(() => {
			held = true;
			setQueueMenu(true);
			sendTrace.record("queue-open");
		}, 500);
	}
	async function queueDraft() {
		const draft = textareaEl?.value ?? value();
		const text = draft.trim();
		if (!text || submitting() || uploading() || props.sessionExists === false) return;
		const sessionId = props.sessionId;
		cancelPress();
		setQueueMenu(false);
		browserDictation.cancel();
		setSubmitting(true);
		try {
			if (localChatDraft()) await parkChatDraft();
			else await lastInputWrite;
			const result = await rpc<{ accepted: boolean; typed: boolean }>("enqueue_agent_command", {
				sessionId,
				text,
				...(localChatDraft() ? { idempotencyKey: randomUuid() } : { expectedDraft: draft }),
			});
			if (!result.accepted) throw new Error("Queue was not accepted");
			props.onQueued?.(sessionId);
			if (localChatDraft()) void chatViewStore.refreshQueue(sessionId).catch(() => {});
			syncedText = "";
			inputRequest = null;
			lastSendAt = Date.now();
			setValue("");
			if (textareaEl) {
				textareaEl.value = "";
				textareaEl.style.height = "auto";
			}
			toastsStore.add(
				"Prompt queued",
				result.typed ? "Submitted at the ready window" : "Waiting for the next ready window",
				"info",
			);
		} catch (error) {
			toastsStore.add(
				"Queue failed",
				`Queue state uncertain, check the session. ${error instanceof Error ? error.message : String(error)}`,
				"error",
				true,
			);
		} finally {
			setSubmitting(false);
		}
	}
	const [uploading, setUploading] = createSignal<string | null>(null);
	const [choiceSending, setChoiceSending] = createSignal(false);
	const [codexNotesMode, setCodexNotesMode] = createSignal(false);
	const localChatDraft = () => !!props.chatMode && !!props.agentType && !props.awaitingInput;
	const atomicReply = () =>
		props.managedSession && props.awaitingInput && !props.choicePrompt && !props.codexQuestionOpen && !codexNotesMode();
	// A multi-question form replaces its prompt without an empty frame between
	// the answered question and the next one, so a new prompt re-arms the buttons too.
	// Keyed on content, not object identity: an identical snapshot redelivered
	// while an answer is in flight must not re-arm the buttons.
	const choiceSignature = createMemo(() => {
		const prompt = props.choicePrompt;
		if (!prompt) return null;
		return JSON.stringify([prompt.title, prompt.options.map((option) => [option.key, option.label])]);
	});
	createEffect(() => {
		choiceSignature();
		setChoiceSending(false);
	});
	let textareaEl: HTMLTextAreaElement | undefined;
	// The local draft baseline, including explicitly requested PTY completions
	// and history replacements. Every edit computes its delta from this text.
	// Until the first local edit, the PTY may already hold a desktop draft.
	// Reconcile that snapshot without importing it into the visible composer.
	let syncedText: string | null = null;
	let inputRequest: { kind: "completion" | "history"; armed: boolean } | null = null;
	// Timestamp of the last Enter (send()). Within POST_SEND_GUARD_MS, all
	// incoming ptyInputLine updates are ignored to prevent a lagging echo of
	// the just-sent command from flashing back into the cleared textarea
	// before the shell advances the prompt.
	let lastSendAt = 0;
	let lastInputWrite: Promise<unknown> | undefined;
	let draftChatMode = !!props.chatMode;
	// The same textarea survives view switches. Transfer its known native draft,
	// but never type a submitted prompt while its enqueue receipt is outstanding.
	createEffect(
		on(
			() => [!!props.chatMode, submitting()] as const,
			([chat, sending]) => {
				if (sending || chat === draftChatMode) return;
				draftChatMode = chat;
				if (props.awaitingInput || props.sessionExists === false) return;
				const transfer = chat ? parkChatDraft() : syncNativeDraft(textareaEl?.value ?? value());
				void transfer.catch(() => {}); // writePty records failures; Send awaits the same write.
			},
		),
	);

	// PTY → textarea sync. The PWA textarea is the source of truth for user
	// input; we stream deltas to the PTY via syncDelta(). Two gates:
	//   1. Post-send guard — within POST_SEND_GUARD_MS of Enter, ignore every
	//      PTY echo (suppresses the ghost flash of the just-sent command).
	//   2. Strict-extension rule — outside the guard, accept a PTY update
	//      only after Tab, if it extends a nonempty syncedText. Explicit
	//      Up/Down requests instead accept one history replacement, including empty.
	// Everything else (prompt redraws, lagging echoes over slow links,
	// unsolicited history replacements, automated voice pastes) is ignored so the
	// textarea can't be clobbered or resurrect a command already sent elsewhere.
	createEffect(() => {
		if (atomicReply()) return;
		const text = props.ptyInputLine ?? "";
		if (!inputRequest?.armed || props.ptyInputLine == null) return;
		if (inputRequest.kind === "completion") {
			if (isPostSendGuardActive(Date.now(), lastSendAt)) return;
			if (!isSupersetEcho(text, syncedText ?? restoredPartial)) return;
		}
		inputRequest = null;
		syncedText = text;
		setValue(text);
		if (textareaEl) {
			textareaEl.value = text;
			autoResize();
		}
		// Completion/history borrowed the native input; Chat retains the returned
		// draft locally so the host FIFO is not blocked by its own partial input.
		if (localChatDraft()) void parkChatDraft().catch(() => {});
	});

	onMount(() => {
		if (!restoredPartial || !textareaEl) return;
		textareaEl.value = restoredPartial;
		autoResize();
	});
	// Keep the current composer text, so leaving the session or a reload does not lose it. A send empties it.
	createEffect(on(value, (text) => saveDictationPartial(props.sessionId, text), { defer: true }));

	function autoResize() {
		if (!textareaEl) return;
		textareaEl.style.height = "auto";
		// Native field sizing follows wrapping without pinning the first paint's height.
		if (globalThis.CSS?.supports?.("field-sizing", "content")) return;
		textareaEl.style.height = Math.min(textareaEl.scrollHeight, 112.5) + "px";
	}

	function writePty(data: string) {
		const sessionId = props.sessionId;
		const send = () => rpc("write_pty", { sessionId, data });
		const write = lastInputWrite ? lastInputWrite.then(send) : send();
		lastInputWrite = write;
		void write.then(
			() => {
				if (lastInputWrite === write) lastInputWrite = undefined;
			},
			(err: unknown) => {
				if (lastInputWrite === write) {
					lastInputWrite = undefined;
					syncedText = null;
				}
				appLogger.warn("network", "Failed to write to PTY", { error: err });
			},
		);
		return write;
	}

	/** Send character deltas to PTY so the remote input stays in sync.
	 *  Uses a minimal end-anchored delta (computeInputDelta) — a mid-line edit
	 *  backspaces only the divergent tail instead of nuking and retyping the
	 *  whole line, which previously caused a keystroke storm and visible mess. */
	function syncDelta(newText: string) {
		inputRequest = null;
		if (atomicReply() || props.sessionExists === false) return;
		if (localChatDraft()) {
			void parkChatDraft().catch(() => {});
			return;
		}
		void syncNativeDraft(newText).catch(() => {});
	}

	function syncNativeDraft(newText: string) {
		const delta = computeInputDelta(syncedText ?? props.ptyInputLine ?? restoredPartial, newText);
		syncedText = newText;
		if (!delta) return lastInputWrite ?? Promise.resolve();
		// A long unframed write loses all but the tail of its first read (#2915).
		// Frame the inserted text only; the backspaces stay plain key events.
		// DEFERRED (2026-11-08) — an agent may collapse a framed paste into one
		// placeholder, so a later mid-text edit can over-delete; needs live evidence.
		const erased = delta.length - delta.replace(/^\x7f+/, "").length;
		return writePty(delta.slice(0, erased) + agentInputPayload(delta.slice(erased), props.agentType));
	}

	function parkChatDraft(): Promise<unknown> {
		inputRequest = null;
		// A null baseline is an unowned desktop draft, not permission to erase it.
		return syncedText === null ? (lastInputWrite ?? Promise.resolve()) : syncNativeDraft("");
	}

	function updateInput(text: string) {
		setValue(text);
		autoResize();
		syncDelta(text);
	}

	const browserDictation = useBrowserDictation({
		sessionId: () => props.sessionId,
		blocked: () => submitting() || !!props.serverVoiceRecording || props.sessionExists === false,
		getDraft: () => textareaEl?.value ?? value(),
		setDraft: (text) => {
			if (textareaEl) textareaEl.value = text;
			updateInput(text);
		},
		onRecording: (active) => props.onBrowserDictating?.(active),
	});

	createEffect(
		on(
			() => props.prefillValue,
			(prefill) => {
				if (!prefill?.text || !localChatDraft() || props.sessionExists === false || submitting() || !textareaEl) return;
				browserDictation.cancel();
				inputRequest = null;
				// Prefill is purely local: only the existing Send/Queue Action may touch the PTY.
				setValue(prefill.text);
				textareaEl.value = prefill.text;
				textareaEl.focus();
				autoResize();
			},
		),
	);

	function handleInput(e: InputEvent & { currentTarget: HTMLTextAreaElement }) {
		browserDictation.cancel();
		updateInput(e.currentTarget.value);
	}

	function insertText(text: string) {
		if (props.sessionExists === false || submitting() || !textareaEl) return;
		browserDictation.cancel();
		textareaEl.setRangeText(text, textareaEl.selectionStart, textareaEl.selectionEnd, "end");
		updateInput(textareaEl.value);
		textareaEl.focus();
	}

	let disposed = false;
	onCleanup(() => {
		disposed = true;
	});
	async function attachFiles(files: File[]): Promise<void> {
		if (!files.length || uploading() || submitting() || atomicReply() || props.sessionExists === false) return;
		const sessionId = props.sessionId;
		const ownsDraft = () => !disposed && props.sessionId === sessionId && props.sessionExists !== false;
		browserDictation.cancel();
		setUploading(files[0].name);
		try {
			for (const file of files) {
				if (!ownsDraft()) break;
				setUploading(file.name);
				try {
					const receipt = await uploadAttachment(file, { kind: "pty", id: sessionId });
					if (receipt.notice) toastsStore.add("Attachment access", receipt.notice, "warn", true);
					if (!ownsDraft()) {
						toastsStore.add(
							"Attachment not added",
							`The session changed during the upload. ${file.name} is at @${receipt.path}`,
							"warn",
							true,
						);
						break;
					}
					const current = textareaEl?.value ?? value();
					const next = `${current}${current && !/\s$/.test(current) ? " " : ""}@${receipt.path}`;
					setValue(next);
					syncDelta(next);
					if (textareaEl) {
						textareaEl.value = next;
						autoResize();
					}
				} catch (err) {
					const message = err instanceof Error ? err.message : String(err);
					toastsStore.add("Attachment failed", `${file.name}: ${message}`, "error", true);
				}
			}
		} finally {
			setUploading(null);
			if (ownsDraft()) textareaEl?.focus();
		}
	}

	function handleSlashSelect(command: string) {
		// Preserve any prefix typed before the slash (e.g. "ciao /he" → "ciao /help ").
		// Without this, a mid-line slash selection would wipe the prefix in the PWA
		// while the agent's buffer still holds it — the two sides diverge.
		const current = textareaEl?.value ?? value();
		const slashIdx = current.lastIndexOf("/");
		const prefix = slashIdx >= 0 ? current.slice(0, slashIdx) : "";
		const text = prefix + command + " ";
		setValue(text);
		syncDelta(text);
		if (textareaEl) {
			textareaEl.value = text;
			textareaEl.focus();
			autoResize();
		}
	}

	function closeSlashMenu() {
		setValue("");
		if (textareaEl) textareaEl.value = "";
		syncDelta("");
	}

	createEffect(() => {
		if (textareaEl) props.onRegisterInsertText?.(insertText);
		props.onRegisterInputKey?.(requestInputKey);
	});

	async function requestInputKey(key: ComposerInputKey) {
		if (props.sessionExists === false || submitting()) return;
		if (localChatDraft()) {
			const draft = textareaEl?.value ?? value();
			try {
				await syncNativeDraft(draft);
				// An edit, Send or view switch can supersede the asynchronous transfer.
				if (submitting() || !localChatDraft()) return;
				if ((textareaEl?.value ?? value()) !== draft) {
					await parkChatDraft();
					return;
				}
			} catch {
				return; // Do not navigate a native composer whose draft transfer failed.
			}
		}
		const data = key === "Tab" ? "\t" : key === "ArrowUp" ? "\x1b[A" : "\x1b[B";
		// A waiting agent can own a picker without a parsed choice_prompt. Keep
		// navigation in the PTY, not in the free-text answer or shell history.
		// A parsed choice_prompt owns the keys the same way.
		const request =
			atomicReply() || props.choicePrompt
				? null
				: key === "Tab"
					? (syncedText ?? restoredPartial).length > 0
						? { kind: "completion" as const, armed: true }
						: null
					: { kind: "history" as const, armed: false };
		inputRequest = request;
		void writePty(data).then(
			() => {
				if (request && inputRequest === request) {
					// DEFERRED (2026-10-10): input_line has no causal request ID.
					// A history response before the HTTP write ack is dropped (missed recall);
					// a delayed unrelated snapshot after the ack can still be mistaken for history.
					request.armed = true;
				}
			},
			() => {
				if (inputRequest === request) inputRequest = null;
			},
		);
	}

	function restoreParkedAfterSend(sessionId: string) {
		if (props.sessionId !== sessionId || (textareaEl?.value ?? value())) return;
		const owner = terminalPromptDraft(sessionId);
		if (!owner.parked()) return;
		owner.restoreAfterSend();
		if (textareaEl) textareaEl.value = owner.text();
		updateInput(owner.text());
	}

	async function send() {
		sendTrace.record("send");
		const text = (textareaEl?.value ?? value()).trim();
		if (!text || props.sessionExists === false || submitting() || uploading()) return;
		const sessionId = props.sessionId;
		const agentType = props.agentType;

		browserDictation.cancel();

		if (localChatDraft()) {
			setSubmitting(true);
			const rollback = props.busy ? () => {} : chatViewStore.beginSubmission(sessionId, text);
			try {
				await parkChatDraft();
				if (props.busy) {
					await rpc("enqueue_agent_command", { sessionId, text, idempotencyKey: randomUuid() });
					props.onQueued?.(sessionId);
					void chatViewStore.refreshQueue(sessionId).catch(() => {});
				} else {
					await sendCommand(
						(data) => rpc("write_pty", { sessionId, data }),
						text,
						agentType,
						undefined,
						true,
						sessionId,
					);
				}
				// Preserve edits made while the request was outstanding.
				if ((textareaEl?.value ?? value()).trim() === text) {
					syncedText = "";
					inputRequest = null;
					lastSendAt = Date.now();
					setValue("");
					if (textareaEl) {
						textareaEl.value = "";
						textareaEl.style.height = "auto";
					}
				}
				restoreParkedAfterSend(sessionId);
			} catch (error) {
				rollback();
				toastsStore.add(
					"Send failed",
					`Check the session before retrying. ${error instanceof Error ? error.message : String(error)}`,
					"error",
					true,
				);
			} finally {
				setSubmitting(false);
			}
			return;
		}
		const rollback = chatViewStore.beginSubmission(sessionId, text);
		if (atomicReply()) {
			setSubmitting(true);
			try {
				const receipt = await rpc<{
					status: string;
					submitted: boolean;
					acknowledged: boolean;
					reason?: string;
					detail?: string;
				}>("submit_agent_reply", { sessionId, input: text });
				if (!receipt.submitted) {
					rollback();
					if (receipt.reason === "selection_required") props.onSelectionRequired?.(sessionId);
					toastsStore.add(
						"Reply not sent",
						receipt.detail ?? receipt.reason ?? "The session is not ready for a reply",
						"error",
						true,
					);
					return;
				}
				if (!receipt.acknowledged) {
					toastsStore.add(
						"Reply sent",
						"The agent did not acknowledge it yet. Check the session before retrying.",
						"warn",
						true,
					);
				}
				setValue("");
				if (textareaEl) textareaEl.value = "";
				restoreParkedAfterSend(sessionId);
			} catch (err) {
				rollback();
				let msg = err instanceof Error ? err.message : String(err);
				if (err instanceof HttpRpcError) {
					try {
						const result: unknown = JSON.parse(err.body);
						const reason =
							typeof result === "object" && result !== null && "reason" in result ? result.reason : undefined;
						const detail =
							typeof result === "object" && result !== null && "detail" in result ? result.detail : undefined;
						if (reason === "selection_required") props.onSelectionRequired?.(sessionId);
						if (typeof detail === "string" && detail.trim()) msg = detail;
						else if (reason === "session_not_found") msg = "This session has ended";
						else if (reason === "agent_not_ready")
							msg = props.awaitingInput
								? "The agent is waiting for input. Check its question before retrying."
								: "The agent is busy. Check the session before retrying.";
						else if (reason === "partial_composer")
							msg = "The agent already has a draft. Check the session before retrying.";
						else if (err.status === 409) msg = "The session is not ready. Check it before retrying.";
					} catch {
						/* Keep the server error for a malformed response. */
					}
				}
				toastsStore.add("Reply not sent", msg, "error", true);
			} finally {
				setSubmitting(false);
			}
			return;
		}

		if (syncedText === null) syncDelta(textareaEl?.value ?? value());
		setSubmitting(true);
		lastSendAt = Date.now();
		inputRequest = null;
		syncedText = "";
		setValue("");
		if (textareaEl) {
			textareaEl.value = "";
			textareaEl.style.height = "auto";
		}
		let draftWritten = false;
		try {
			// Let the final live delta reach the PTY, then leave the agent's
			// paste-burst window before pressing Enter.
			await lastInputWrite;
			draftWritten = true;
			await waitForAgentEnterGap(agentType);
			await retryWrite(() => rpc("write_pty", { sessionId, data: "\r" }));
			setCodexNotesMode(false);
			// The restored draft is a live PTY write: keep it out of the Enter's read.
			await waitForAgentEnterGap(agentType);
			restoreParkedAfterSend(sessionId);
		} catch (err) {
			rollback();
			// The PTY still holds the typed line. Keep the composer and the sync
			// baseline on it, or the next edit is typed onto the stale command.
			if (!(textareaEl?.value ?? value())) {
				syncedText = draftWritten ? text : null;
				setValue(text);
				if (textareaEl) {
					textareaEl.value = text;
					autoResize();
				}
			}
			const msg = err instanceof Error ? err.message : String(err);
			appLogger.error("network", `Failed to send command after retries: ${msg}`);
			toastsStore.add("Send failed", `Could not send command: ${msg}`, "error", true);
		} finally {
			setSubmitting(false);
		}
	}

	function handleKeyDown(e: KeyboardEvent) {
		if (e.isComposing || e.keyCode === 229) return;
		if (promptKeyAction(e) === "park") {
			e.preventDefault();
			e.stopPropagation();
			if (e.repeat || submitting() || props.sessionExists === false) return;
			browserDictation.cancel();
			const owner = promptDraft();
			owner.set(textareaEl?.value ?? value());
			owner.parkOrSwap();
			const next = owner.text();
			if (textareaEl) textareaEl.value = next;
			updateInput(next);
			return;
		}
		if (props.sessionExists === false) {
			e.preventDefault();
			return;
		}
		if (atomicReply() && e.key === "Tab") return;
		if (atomicReply() && e.key === "Escape") {
			e.preventDefault();
			setValue("");
			if (textareaEl) textareaEl.value = "";
			return;
		}
		if (e.key === "Tab") {
			e.preventDefault();
			requestInputKey("Tab");
			return;
		}
		if (promptKeyAction(e) === "send") {
			e.preventDefault();
			send();
		}
		if (e.key === "Escape") {
			inputRequest = null;
			writePty("\x1b");
			syncedText = "";
			setValue("");
			if (textareaEl) {
				textareaEl.value = "";
			}
		}
	}

	const slashItems = () => props.slashItems ?? [];
	const showDropup = () => props.sessionExists !== false && value().includes("/") && slashItems().length > 0;
	const showChoicePrompt = () => !!props.choicePrompt && !codexNotesMode();

	async function handleChoiceSelect(key: string) {
		if (choiceSending() || props.sessionExists === false) return;
		// Acknowledgements can outlive the detail screen. Keep the whole answer
		// bound to the session and dialog that owned the tap, not live props.
		const sessionId = props.sessionId;
		const prompt = props.choicePrompt;
		const agentType = props.agentType;
		setChoiceSending(true);
		try {
			const write = (data: string) => rpc<void>("write_pty", { sessionId, data });
			await sendNativeChoice(write, prompt, agentType, key, () => {
				setCodexNotesMode(true);
				textareaEl?.focus();
			});
			// Navigation reveals native rows; it does not submit the question.
			if (prompt?.selection_mode === "navigate-only" && key !== "↵") setChoiceSending(false);
		} catch (err) {
			setChoiceSending(false);
			appLogger.warn("terminal", "ChoicePrompt sendPtyKey failed", { error: err });
			const msg = err instanceof Error ? err.message : String(err);
			toastsStore.add("Send failed", `Could not send choice: ${msg}`, "error", true);
		}
	}

	return (
		<div class={styles.form}>
			<Show when={uploading()}>
				{(name) => (
					<div class={styles.uploading} role="status">
						Uploading {name()}…
					</div>
				)}
			</Show>
			<Show when={props.questionText && !showChoicePrompt()}>
				<div class={styles.question} role="status">
					{props.questionText}
				</div>
			</Show>
			<Show when={showChoicePrompt()}>
				<ChoicePromptOverlay prompt={props.choicePrompt!} disabled={choiceSending()} onSelect={handleChoiceSelect} />
			</Show>
			<Show when={showDropup() && !showChoicePrompt()}>
				<SlashMenuOverlay
					items={slashItems()}
					sessionId={props.sessionId}
					onSelect={handleSlashSelect}
					onClose={closeSlashMenu}
				/>
			</Show>
			<MobileComposerMenu
				disabled={submitting() || props.sessionExists === false}
				uploading={!!uploading()}
				onAttach={atomicReply() ? undefined : (files) => void attachFiles(files)}
				onQueue={() => void queueDraft()}
				queueDisabled={!value().trim()}
				queueOnly={queueMenu()}
				onClose={() => setQueueMenu(false)}
				onCommands={!atomicReply() && (props.agentType || slashItems().length > 0) ? () => insertText("/") : undefined}
			/>
			{/* DEFERRED (2026-10-14) — aiChatDraft parking is an ACP singleton, not an independent PTY draft store. */}

			<div class={styles.composer}>
				<textarea
					data-control-layout="composer"
					ref={textareaEl}
					class={styles.input}
					placeholder="Type a command..."
					onInput={handleInput}
					onPaste={(event) => {
						const input = event.currentTarget;
						const text = spacedUrlPaste(
							event.clipboardData?.getData("text/plain") ?? "",
							input.value.charAt(input.selectionEnd),
						);
						if (text === null) return;
						event.preventDefault();
						insertText(text);
					}}
					onKeyDown={handleKeyDown}
					autocomplete="off"
					autocorrect={keyboardCorrection.enabled() ? "on" : "off"}
					spellcheck={keyboardCorrection.enabled()}
					autocapitalize={keyboardCorrection.enabled() ? "sentences" : "off"}
					inputmode="text"
					rows={1}
					disabled={props.sessionExists === false || submitting()}
				/>
				<MobileDictationButton
					dictation={browserDictation}
					disabled={submitting() || !!props.serverVoiceRecording || props.sessionExists === false}
				/>
			</div>
			<Button
				shape="icon"
				variant="primary"
				circular
				class={styles.send}
				type="button"
				aria-label="Send"
				disabled={props.sessionExists === false || submitting() || !!uploading()}
				aria-haspopup="menu"
				aria-expanded={queueMenu()}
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
				onContextMenu={(event) => event.preventDefault()}
				onClick={(event) => {
					sendTrace.record("click", event);
					if (held) {
						held = false;
						return;
					}
					setQueueMenu(false);
					void send();
				}}
			>
				<svg width="18" height="18" viewBox="0 0 24 24" fill="currentColor">
					<path d="M2.01 21L23 12 2.01 3 2 10l15 2-15 2z" />
				</svg>
			</Button>
		</div>
	);
}
