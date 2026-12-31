import { createEffect, createMemo, createSignal, on, onCleanup, onMount, Show } from "solid-js";
import { getCtrlEnterSequence } from "../../agents";
import { ComposeControl } from "../../components/shared/ComposeControl";
import type { ComposeEditor } from "../../components/shared/composeControlLogic";
import { uploadAttachment } from "../../services/uploadAttachment";
import { appLogger } from "../../stores/appLogger";
import { chatViewStore } from "../../stores/chatView";
import { terminalPromptDraft } from "../../stores/terminalPromptDraft";
import { toastsStore } from "../../stores/toasts";
import { HttpRpcError, rpc } from "../../transport";
import { spacedUrlPaste } from "../../utils/pastedUrl";
import { randomUuid } from "../../utils/randomId";
import { sendCommand, waitForAgentEnterGap } from "../../utils/sendCommand";
import { CHOICE_CHANGED, choiceSignature, sendNativeChoice } from "../../utils/sendNativeChoice";
import type { ChoicePrompt, SlashMenuItem } from "../useSessions";
import { withAgentRequestDeadline } from "../utils/agentRequest";
import { createDialogGuard } from "../utils/dialogGuard";
import { composerSubmissionKey, loadDictationPartial, saveDictationPartial } from "../utils/dictationPartial";
import { retryWrite } from "../utils/retryWrite";
import { submitAgentReply } from "../utils/submitAgentReply";
import { ChoicePromptOverlay } from "./ChoicePromptOverlay";
import styles from "./CommandInput.module.css";
import { SlashMenuOverlay } from "./SlashMenuOverlay";
import { type ComposerInputKey, computeInputDelta, isPostSendGuardActive, isSupersetEcho } from "./syncGuards";

interface CommandInputProps {
	/** CLI and Chat share the same local agent draft. */
	chatMode?: boolean;
	/** False until an authoritative session snapshot is available. */
	stateKnown?: boolean;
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
	/** Visibility does not change the active question or its delivery capabilities. */
	choicePromptVisible?: boolean;
	/** Native free-text question, opened explicitly by the user. */
	questionText?: string;
	/** The Codex question panel has been opened with Shift+Left in this view. */
	codexQuestionOpen?: boolean;
	/** Managed agent waiting for a free-text answer. */
	managedSession?: boolean;
	awaitingInput?: boolean;
	/** Keep a queued reply bound to the open question, independent of its presentation. */
	replyToQuestion?: boolean;
	sessionExists?: boolean;
	/** Registers character insertion through the same path as composer typing. */
	onRegisterInsertText?: (fn: (text: string) => void) => void;
	/** Routes keybar completion/history through the composer input request. */
	onRegisterInputKey?: (fn: (key: ComposerInputKey) => void) => void;
	onRegisterSubmit?: (fn: (intent?: "ctrl") => boolean) => void;
}

export function CommandInput(props: CommandInputProps) {
	const promptDraft = createMemo(() => terminalPromptDraft(props.sessionId));
	// Offer a restored typed or dictated draft without writing on mount. The PTY may
	// have changed while this client was away; reconcile it on the first explicit edit/send.
	const restoredPartial = loadDictationPartial(props.sessionId);
	const [value, setValue] = createSignal(restoredPartial);
	const [submitting, setSubmitting] = createSignal(false);
	async function queueDraft() {
		const draft = textareaEl?.value ?? value();
		const text = draft.trim();
		if (!text || !stateKnown() || submitting() || uploading() || props.sessionExists === false) return false;
		const sessionId = props.sessionId;
		textareaEl?.cancelDictation();
		setSubmitting(true);
		try {
			const result = localAgentDraft()
				? await composerOperation("queue", text, submissionKey(text))
				: await withAgentRequestDeadline((signal) =>
						rpc<{ accepted: boolean; typed: boolean }>(
							"enqueue_agent_command",
							{ sessionId, text, expectedDraft: draft },
							undefined,
							signal,
						),
					);
			if (disposed) return false;
			if (!result.accepted) throw new Error("Queue was not accepted");
			props.onQueued?.(sessionId);
			if (localAgentDraft()) void chatViewStore.refreshQueue(sessionId).catch(() => {});
			forgetNativeDraft();
			inputRequest = null;
			lastSendAt = Date.now();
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
			return false;
		} finally {
			setSubmitting(false);
		}
	}
	const [uploading, setUploading] = createSignal<string | null>(null);
	const [choiceSending, setChoiceSending] = createSignal(false);
	const [codexNotesMode, setCodexNotesMode] = createSignal(false);
	const stateKnown = () => props.stateKnown ?? props.agentType !== undefined;
	const localAgentDraft = () => !!props.agentType;
	const submissionKey = (text: string) => composerSubmissionKey(props.sessionId, text, randomUuid);
	// A question gets the text as one checked reply, never one character at a time:
	// a dialog takes the first letter or the Enter as an answer.
	const atomicReply = () =>
		props.managedSession && props.awaitingInput && !props.codexQuestionOpen && !codexNotesMode();
	const textQuestion = () => atomicReply() && !props.choicePrompt;
	// A multi-question form replaces its prompt without an empty frame between
	// the answered question and the next one, so a new prompt re-arms the buttons too.
	// Keyed on content, not object identity: an identical snapshot redelivered
	// while an answer is in flight must not re-arm the buttons.
	const openDialog = createMemo(() => choiceSignature(props.choicePrompt));
	createEffect(() => {
		openDialog();
		setChoiceSending(false);
	});
	const dialog = createDialogGuard(() => props.choicePrompt);
	// The text answers the dialog that was open when the person began to type it.
	// Nobody knows that for a restored draft, so it answers no choice dialog before an edit.
	let typedForDialog: string | null = null;
	let typedForKnown = !!restoredPartial;
	createEffect(
		on(
			value,
			(text) => {
				if (text && !typedForKnown) typedForDialog = dialog.seen();
				typedForKnown = !!text;
			},
			{ defer: true },
		),
	);
	function refuseReply(reason: string) {
		toastsStore.add("Reply not sent", reason, "error", true);
	}
	let textareaEl: ComposeEditor | undefined;
	let syncedText: string | null = null; // Plain shells still stream their edits.
	type HostComposer = { text: string; revision: number; known: boolean };
	let hostComposer: HostComposer | undefined;
	function forgetNativeDraft() {
		syncedText = "";
		hostComposer = undefined;
	}
	async function readHost(signal: AbortSignal) {
		const result = await rpc<{ composer: HostComposer }>(
			"submit_agent_reply",
			{
				sessionId: props.sessionId,
				input: "",
				composerAction: "snapshot",
			},
			undefined,
			signal,
		);
		if (disposed) throw new Error("This composer is closed");
		const draft = textareaEl?.value ?? value();
		const host = result.composer;
		if (!host?.known)
			throw new Error(
				"Native input is unknown after navigation. Submit or clear it before retrying; your phone draft is kept.",
			);
		if (host.text && !draft) {
			if (!(textareaEl?.value ?? value())) {
				setValue(host.text);
				if (textareaEl) textareaEl.value = host.text;
			}
		} else if (host.text && host.text !== draft && host.revision !== hostComposer?.revision) {
			throw new Error("The agent has a different draft. Check the session before sending.");
		}
		hostComposer = host;
		return host;
	}
	function refreshHost() {
		hostComposer = undefined;
		if (!disposed) void withAgentRequestDeadline((signal) => readHost(signal)).catch(() => {});
	}
	async function expectedNativeRevision(signal: AbortSignal) {
		await lastInputWrite?.catch(() => {});
		signal.throwIfAborted();
		return (await readHost(signal)).revision;
	}
	async function composerOperation(action: "replace" | "queue" | "reply", text: string, key?: string) {
		return withAgentRequestDeadline(async (signal) => {
			if (action !== "replace") await lastInputWrite?.catch(() => {});
			signal.throwIfAborted();
			const expectedRevision =
				action !== "replace"
					? (await readHost(signal)).revision
					: (hostComposer?.revision ?? (await readHost(signal)).revision);
			try {
				const result = await rpc<{ accepted: boolean; submitted?: boolean; typed: boolean; composer?: HostComposer }>(
					"submit_agent_reply",
					{
						sessionId: props.sessionId,
						input: text,
						composerAction: action,
						expectedRevision,
						idempotencyKey: key,
					},
					undefined,
					signal,
				);
				if (!result.accepted && !result.submitted) throw new Error("The host did not accept the composer operation");
				if (!disposed) hostComposer = result.composer;
				return result;
			} catch (error) {
				refreshHost();
				throw error;
			}
		});
	}
	let inputRequest: { kind: "completion" | "history"; armed: boolean } | null = null;
	// Timestamp of the last Enter (send()). Within POST_SEND_GUARD_MS, all
	// incoming ptyInputLine updates are ignored to prevent a lagging echo of
	// the just-sent command from flashing back into the cleared textarea
	// before the shell advances the prompt.
	let lastSendAt = 0;
	let lastInputWrite: Promise<unknown> | undefined;

	// PTY → textarea sync. The PWA textarea is the source of truth for user
	// input; shells stream deltas, agents transfer only on explicit keys. Two gates:
	//   1. Post-send guard — within POST_SEND_GUARD_MS of Enter, ignore every
	//      PTY echo (suppresses the ghost flash of the just-sent command).
	//   2. Strict-extension rule — outside the guard, accept a PTY update
	//      only after Tab, if it extends a nonempty syncedText. Explicit
	//      Up/Down requests instead accept one history replacement, including empty.
	// Everything else (prompt redraws, lagging echoes over slow links,
	// unsolicited history replacements, automated voice pastes) is ignored so the
	// textarea can't be clobbered or resurrect a command already sent elsewhere.
	createEffect(() => {
		if (atomicReply() || localAgentDraft()) return;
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
		}
	});

	onMount(() => {
		if (localAgentDraft()) void withAgentRequestDeadline((signal) => readHost(signal)).catch(() => {});
		if (!restoredPartial || !textareaEl) return;
		textareaEl.value = restoredPartial;
	});
	// Keep the current composer text, so leaving the session or a reload does not lose it. A send empties it.
	createEffect(on(value, (text) => saveDictationPartial(props.sessionId, text), { defer: true }));

	/** `composerText` marks typed text, which the host refuses while a dialog would take it. */
	function writePty(data: string, composerText = false) {
		const sessionId = props.sessionId;
		const send = () =>
			localAgentDraft()
				? withAgentRequestDeadline((signal) => rpc("write_pty", { sessionId, data, composerText }, undefined, signal))
				: rpc("write_pty", { sessionId, data, composerText });
		const write = lastInputWrite ? lastInputWrite.then(send) : send();
		lastInputWrite = write;
		void write.then(
			() => {
				if (lastInputWrite === write) lastInputWrite = undefined;
			},
			(err: unknown) => {
				if (lastInputWrite === write) {
					lastInputWrite = undefined;
					if (!localAgentDraft()) syncedText = null;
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
		if (!stateKnown() || atomicReply() || props.choicePrompt || props.sessionExists === false) return;
		if (localAgentDraft()) {
			if (!/^\/[^\s/]*$/.test(newText)) return;
		} else if (/[\r\n]/.test(newText)) {
			// Keep the native shell empty while the multiline draft is local.
			void syncNativeDraft("").catch(() => {});
			return;
		}
		void syncNativeDraft(newText).catch(() => {});
	}

	let nativeTransfer: { text: string; promise: Promise<void> } | undefined;
	function syncNativeDraft(newText: string) {
		if (nativeTransfer?.text === newText) return nativeTransfer.promise;
		const sessionId = props.sessionId;
		const agentDraft = localAgentDraft();
		const inputLine = props.ptyInputLine;
		const transfer = async () => {
			if (disposed && agentDraft) return;
			if (agentDraft) {
				await composerOperation("replace", newText);
				return;
			}
			const restoredNative = /[\r\n]/.test(restoredPartial) ? "" : restoredPartial;
			const before = syncedText ?? inputLine ?? restoredNative;
			const delta = computeInputDelta(before, newText);
			if (delta) await rpc("write_pty", { sessionId, data: delta, composerText: true });
			syncedText = newText;
		};
		const write = lastInputWrite ? lastInputWrite.then(transfer) : transfer();
		lastInputWrite = write;
		nativeTransfer = { text: newText, promise: write };
		void write.then(
			() => {
				if (lastInputWrite === write) lastInputWrite = undefined;
				if (nativeTransfer?.promise === write) nativeTransfer = undefined;
			},
			(error) => {
				if (lastInputWrite === write) lastInputWrite = undefined;
				if (nativeTransfer?.promise === write) nativeTransfer = undefined;
				appLogger.warn("network", "Native draft transfer was not acknowledged", { error });
			},
		);
		return write;
	}

	function updateInput(text: string) {
		setValue(text);
		syncDelta(text);
	}

	createEffect(
		on(
			() => props.prefillValue,
			(prefill) => {
				if (!prefill?.text || !localAgentDraft() || props.sessionExists === false || submitting() || !textareaEl)
					return;
				textareaEl?.cancelDictation();
				inputRequest = null;
				// Prefill is purely local: only the existing Send/Queue Action may touch the PTY.
				setValue(prefill.text);
				textareaEl.value = prefill.text;
				textareaEl.focus();
			},
		),
	);

	function insertText(text: string) {
		if (props.sessionExists === false || submitting() || !textareaEl) return;
		textareaEl?.cancelDictation();
		textareaEl.setRangeText(text, textareaEl.selectionStart, textareaEl.selectionEnd, "end");
		updateInput(textareaEl.value);
		textareaEl.focus();
	}

	let disposed = false;
	onCleanup(() => {
		disposed = true;
	});
	async function attachFiles(files: File[]): Promise<void> {
		if (!files.length || uploading() || submitting() || textQuestion() || props.sessionExists === false) return;
		const sessionId = props.sessionId;
		const ownsDraft = () => !disposed && props.sessionId === sessionId && props.sessionExists !== false;
		textareaEl?.cancelDictation();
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
		if (localAgentDraft() && !atomicReply() && !props.choicePrompt) void syncNativeDraft(text).catch(() => {});
		else syncDelta(text);
		if (textareaEl) {
			textareaEl.value = text;
			textareaEl.focus();
		}
	}

	function closeSlashMenu() {
		setValue("");
		if (textareaEl) textareaEl.value = "";
		if (localAgentDraft() && !atomicReply() && !props.choicePrompt) {
			void syncNativeDraft("").catch(() => {});
		} else syncDelta("");
	}

	createEffect(() => {
		props.onRegisterInputKey?.(requestInputKey);
	});

	async function requestInputKey(key: ComposerInputKey) {
		if (!stateKnown() || props.sessionExists === false || submitting()) return;
		if (!localAgentDraft() && /[\r\n]/.test(textareaEl?.value ?? value())) return;
		if (localAgentDraft() && key === "Tab" && showDropup()) {
			const item = slashItems().find((item) => item.highlighted) ?? slashItems()[0];
			if (item) handleSlashSelect(item.command);
			return;
		}
		if (localAgentDraft() && !atomicReply() && !props.choicePrompt) {
			const draft = textareaEl?.value ?? value();
			try {
				await syncNativeDraft(draft);
				// An edit, Send or view switch can supersede the asynchronous transfer.
				if (disposed || submitting() || !localAgentDraft()) return;
				if ((textareaEl?.value ?? value()) !== draft) {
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
		if (localAgentDraft()) hostComposer = undefined;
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

	async function send() {
		const rawDraft = textareaEl?.value ?? value();
		const text = rawDraft.trim();
		if (!text || !stateKnown() || props.sessionExists === false || submitting() || uploading()) return false;
		const sessionId = props.sessionId;
		const agentType = props.agentType;

		textareaEl?.cancelDictation();

		if (localAgentDraft() && !props.awaitingInput) {
			setSubmitting(true);
			const rollback = props.busy ? () => {} : chatViewStore.beginSubmission(sessionId, text);
			try {
				await composerOperation(props.replyToQuestion ? "reply" : "queue", text, submissionKey(text));
				props.onQueued?.(sessionId);
				if (disposed) return false;
				void chatViewStore.refreshQueue(sessionId).catch(() => {});
				// Preserve edits made while the request was outstanding.
				if ((textareaEl?.value ?? value()).trim() === text) {
					forgetNativeDraft();
					inputRequest = null;
					lastSendAt = Date.now();
				}
			} catch (error) {
				rollback();
				toastsStore.add(
					"Send failed",
					`Check the session before retrying. ${error instanceof Error ? error.message : String(error)}`,
					"error",
					true,
				);
				return false;
			} finally {
				setSubmitting(false);
			}
			return;
		}
		if (atomicReply() && typedForDialog !== dialog.open()) {
			// The next edit is made at the dialog that is open now.
			typedForKnown = false;
			refuseReply("This text was not typed for the open question. Edit it or choose an option.");
			return false;
		}
		const rollback = chatViewStore.beginSubmission(sessionId, text);
		const answeredDialog = openDialog();
		if (localAgentDraft()) {
			setSubmitting(true);
			try {
				const sent = await submitAgentReply({
					sessionId,
					text,
					idempotencyKey: submissionKey(text),
					prepareInput: expectedNativeRevision,
					composerAction: "reply",
					onQueued: () => {
						rollback();
						props.onQueued?.(sessionId);
						void chatViewStore.refreshQueue(sessionId).catch(() => {});
					},
					awaitingInput: () => props.awaitingInput,
					answerWithOption: async (refusal) => {
						const tapped = await tapNamedOption(sessionId, answeredDialog, refusal);
						if (tapped) rollback();
						return tapped;
					},
					onSelectionRequired: props.onSelectionRequired,
				});
				if (!sent) {
					refreshHost();
					rollback();
					return false;
				}
				if (disposed) return false;
				forgetNativeDraft();
				inputRequest = null;
				lastSendAt = Date.now();
			} finally {
				setSubmitting(false);
			}
			return;
		}

		if (syncedText === null) syncDelta(textareaEl?.value ?? value());
		setSubmitting(true);
		lastSendAt = Date.now();
		inputRequest = null;
		try {
			await lastInputWrite;
			const multiline = /[\r\n]/.test(rawDraft);
			await syncNativeDraft(multiline ? "" : text);
			await waitForAgentEnterGap(agentType);
			if (multiline) {
				// Encode through the shared command path, but own paste and Enter in
				// one shell request so navigation cannot leave an Enter-only retry.
				const parts: string[] = [];
				await sendCommand(
					async (data) => {
						if (data) parts.push(data);
					},
					text,
					agentType,
					undefined,
					true,
					undefined,
					false,
				);
				// Never retry a non-idempotent paste after a lost acknowledgement.
				await rpc("write_pty_parts", { sessionId, parts, composerText: true });
			} else {
				await sendCommand(
					async (data) => {
						if (data) await retryWrite(() => rpc("write_pty", { sessionId, data, composerText: true }));
					},
					"",
					agentType,
					undefined,
					true,
					undefined,
					false,
				);
			}
			syncedText = "";
			setCodexNotesMode(false);
			// The restored draft is a live PTY write: keep it out of the Enter's read.
			await waitForAgentEnterGap(agentType);
		} catch (err) {
			rollback();
			// Keep the last acknowledged native draft so a failed Enter does not
			// cause the next Send to append another copy of the command.
			const msg = err instanceof HttpRpcError ? err.detail : err instanceof Error ? err.message : String(err);
			appLogger.error("network", `Failed to send command after retries: ${msg}`);
			toastsStore.add("Send failed", `Could not send command: ${msg}`, "error", true);
			return false;
		} finally {
			setSubmitting(false);
		}
	}

	function inputKey(key: string) {
		if (props.sessionExists === false) return true;
		if (textQuestion() && key === "Tab") return false;
		if (textQuestion() && key === "Escape") {
			setValue("");
			if (textareaEl) textareaEl.value = "";
			return true;
		}
		if (key === "Tab") {
			void requestInputKey("Tab");
			return true;
		}
		if (key === "Escape") {
			inputRequest = null;
			void writePty("\x1b");
			syncedText = "";
			setValue("");
			if (textareaEl) textareaEl.value = "";
			return true;
		}
		return false;
	}

	const slashItems = () => props.slashItems ?? [];
	const showDropup = () => props.sessionExists !== false && value().includes("/") && slashItems().length > 0;
	const showChoicePrompt = () => !!props.choicePrompt && props.choicePromptVisible !== false && !codexNotesMode();

	/** The host refuses text at a choice dialog and names the option that the text means.
	 *  A dialog that replaced the answered one gets no tap, also when its id is the same. The
	 *  tap carries the dialog signature, so the host refuses it at a later change. */
	async function tapNamedOption(sessionId: string, answeredDialog: string | null, refusal: unknown): Promise<boolean> {
		const option = (refusal as { option?: { dialog_id?: string; key: string } } | null)?.option;
		if (!option || props.sessionId !== sessionId) return false;
		if (answeredDialog === null || openDialog() !== answeredDialog) return false;
		if (props.choicePrompt?.dialog_id !== option.dialog_id) return false;
		return handleChoiceSelect(option.key);
	}

	async function handleChoiceSelect(key: string): Promise<boolean> {
		if (choiceSending() || props.sessionExists === false) return false;
		// Acknowledgements can outlive the detail screen. Keep the whole answer
		// bound to the session and dialog that owned the tap, not live props.
		const sessionId = props.sessionId;
		const prompt = props.choicePrompt;
		const agentType = props.agentType;
		setChoiceSending(true);
		try {
			const write = (parts: string[], expectedChoiceSignature?: string) =>
				rpc<void>("write_pty_parts", { sessionId, parts, expectedChoiceSignature });
			const staysOpen = await sendNativeChoice(write, prompt, agentType, key, () => {
				setCodexNotesMode(true);
				textareaEl?.focus();
			});
			if (staysOpen) setChoiceSending(false);
			return true;
		} catch (err) {
			setChoiceSending(false);
			appLogger.warn("terminal", "Native choice answer failed", { error: err });
			const msg = err instanceof Error ? err.message : String(err);
			toastsStore.add("Send failed", `Could not send choice: ${msg}`, "error", true);
			return false;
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
				<ChoicePromptOverlay
					prompt={props.choicePrompt!}
					disabled={choiceSending()}
					onPress={dialog.press}
					onSelect={(key) => {
						if (dialog.stale()) refuseReply(CHOICE_CHANGED);
						else void handleChoiceSelect(key);
					}}
				/>
			</Show>
			<Show when={showDropup() && !showChoicePrompt()}>
				<SlashMenuOverlay
					items={slashItems()}
					sessionId={props.sessionId}
					onSelect={handleSlashSelect}
					onClose={closeSlashMenu}
				/>
			</Show>
			<ComposeControl
				mobile
				onRegisterSubmit={(submit) =>
					props.onRegisterSubmit?.((intent) => {
						if (!localAgentDraft() && (textareaEl?.value ?? value()).trim()) {
							insertText("\n");
							return true;
						}
						if (intent === "ctrl" && localAgentDraft() && !props.choicePrompt) {
							if (getCtrlEnterSequence(props.agentType) === "\n") insertText("\n");
							else
								void syncNativeDraft(textareaEl?.value ?? value())
									.then(() => {
										if (!disposed) {
											hostComposer = undefined;
											return writePty(getCtrlEnterSequence(props.agentType));
										}
									})
									.catch(() => {});
							return true;
						}
						if (!localAgentDraft() || props.choicePrompt || !(textareaEl?.value ?? value()).trim()) return false;
						submit();
						return true;
					})
				}
				label="Command"
				placeholder="Type a command..."
				litWhenEmpty
				ref={(editor) => {
					textareaEl = editor;
					props.onRegisterInsertText?.(insertText);
				}}
				port={{
					identity: () => props.sessionId,
					draft: promptDraft,
					value,
					setValue: updateInput,
					captureValue: () => {
						const sessionId = props.sessionId;
						const current = () => !disposed && props.sessionId === sessionId;
						return {
							get: () => (current() ? value() : loadDictationPartial(sessionId)),
							set: (text) => {
								saveDictationPartial(sessionId, text);
								if (current()) updateInput(text);
							},
						};
					},
					pending: submitting,
					blocked: () => props.sessionExists === false || !!uploading(),
					send,
					inputKey,
					dictation: {
						sessionId: () => props.sessionId,
						blocked: () => !!props.serverVoiceRecording,
						onRecording: props.onBrowserDictating,
					},
					queue: {
						enabled: () => !!props.agentType && !textQuestion(),
						send: queueDraft,
						count: () => chatViewStore.state.queued[props.sessionId]?.length ?? 0,
						list: async () => {
							await chatViewStore.refreshQueue(props.sessionId);
							return chatViewStore.state.queued[props.sessionId] ?? [];
						},
						clear: async () => {
							await rpc("clear_queued_agent_commands", { sessionId: props.sessionId });
							await chatViewStore.refreshQueue(props.sessionId);
						},
						remove: async (commandId) => {
							await rpc("remove_queued_agent_command", { sessionId: props.sessionId, commandId });
							await chatViewStore.refreshQueue(props.sessionId);
						},
						canSteer: () => !props.awaitingInput,
						steer: async (commandId) => {
							const sessionId = props.sessionId;
							try {
								await rpc("send_queued_agent_command_now", { sessionId, commandId });
							} finally {
								await chatViewStore.refreshQueue(sessionId);
							}
						},
						recall: async () => {
							const sessionId = props.sessionId;
							await chatViewStore.refreshQueue(sessionId);
							const newest = chatViewStore.state.queued[sessionId]
								?.filter((item) => item.kind === "user_command")
								.at(-1);
							if (!newest || props.sessionId !== sessionId) return null;
							if (!(await rpc<boolean>("remove_queued_agent_command", { sessionId, commandId: newest.id })))
								return null;
							await chatViewStore.refreshQueue(sessionId);
							return newest.text;
						},
					},
					attachments: textQuestion()
						? undefined
						: {
								pick: attachFiles,
								pending: () => !!uploading(),
								paste: (event, input) => {
									const text = spacedUrlPaste(
										event.clipboardData?.getData("text/plain") ?? "",
										input.value.charAt(input.selectionEnd),
									);
									if (text !== null) {
										event.preventDefault();
										insertText(text);
									}
								},
							},
				}}
			/>
		</div>
	);
}
