import { createEffect, createMemo, createSignal, on } from "solid-js";
import { uploadAttachment } from "../../services/uploadAttachment";
import { pastedImageFiles } from "../../utils/pastedImage";
import { spacedUrlPaste } from "../../utils/pastedUrl";
import { createChatSendPort } from "../shared/chatSendPort";
import { compactCommand } from "../shared/compactCommand";
import type { ComposeCommand, ComposeEditor, ComposePort } from "../shared/composeControlLogic";
import { aiChatDraft } from "./draft";
import { SESSION_SETTINGS_UNAVAILABLE, sessionSelectOptions, sessionSummary } from "./SessionControls";
import type { AcpChat } from "./useAcpChat";

export interface ChatComposeProps {
	chat: AcpChat;
	editorRef?: (input: ComposeEditor) => void;
	onSend?: AcpChat["send"];
	sendBlocked?: boolean;
	mobileAttachments?: boolean;
	onSessionSettings?: () => void;
	sharedFile?: File | null;
	onSharedFileConsumed?: () => void;
}

/** ACP is a capability port; editing, parking, command selection and sending live in ComposeControl. */
export function createChatComposePort(props: ChatComposeProps) {
	const [uploading, setUploading] = createSignal(false);
	const [resettingContext, setResettingContext] = createSignal(false);
	const [notice, setNotice] = createSignal<string | null>(null);
	const [contextOpen, setContextOpen] = createSignal(false);
	const commands = createMemo<ComposeCommand[]>(() => {
		const chat = props.chat;
		const live = !!chat.sessionId() && !!chat.connectionId?.();
		const busy = chat.busy();
		const host: ComposeCommand[] = [
			{
				name: "new",
				description: "Start a new conversation",
				run: () => chat.startSession(),
			},
			{
				name: "clear",
				description: "Clear agent context by starting a new conversation",
				unavailable:
					busy || chat.held?.()
						? "Wait for the current turn to finish before clearing context."
						: !live || chat.phase() === "starting"
							? "Open a conversation before clearing context."
							: undefined,
				// New selects an empty agent session without deleting the old history.
				// Preserve the source tab's draft and attachments; only the new tab is empty.
				preserveDraft: true,
				run: () => {
					setResettingContext(true);
					return chat
						.startSession(undefined, true)
						.catch((error: unknown) => setNotice(error instanceof Error ? error.message : String(error)))
						.finally(() => setResettingContext(false));
				},
			},
		];
		if (live) {
			host.push({
				name: "quit",
				description: "End the AI Chat connection (alias /q)",
				run: () => chat.stop(),
			});
			host.push({
				name: "usage",
				description: "Show current context usage and cost",
				run: () => {
					const usage = chat.usage();
					setNotice(
						usage
							? `Context ${usage.used} / ${usage.size} tokens (${Math.round((usage.used / usage.size) * 100)}%)${usage.cost ? ` · ${usage.cost.currency} ${usage.cost.amount}` : " · Cost: unknown"}`
							: "No usage has been reported for this conversation.",
					);
				},
			});
		}
		// The `/compact` of the agent itself stays a prompt, which can carry instructions.
		if (live && chat.capabilities?.()?.egoCompactVersion != null) host.push(compactCommand(chat)!);
		if (live && chat.capabilities?.()?.fork)
			host.push({
				name: "fork",
				description: "Fork the conversation into a new tab",
				unavailable:
					busy && !chat.capabilities?.()?.forkAtMessage
						? "This agent cannot fork a completed turn while another turn runs."
						: undefined,
				run: () => chat.fork(),
			});
		if (live && chat.capabilities?.()?.egoHoldVersion != null) {
			host.push({
				name: "pause",
				description: "Pause the current turn",
				unavailable: !busy || chat.held() ? "Pause is available while a turn is running." : undefined,
				run: () => chat.pause(),
			});
			host.push({
				name: "resume",
				description: "Resume the paused turn",
				unavailable: !chat.held() ? "Resume is available while a turn is paused." : undefined,
				run: () => chat.resume(),
			});
		}
		const hostNames = new Set(host.map((command) => command.name));
		if (hostNames.has("quit")) hostNames.add("q");
		return [...host, ...(chat.availableCommands?.() ?? []).filter((command) => !hostNames.has(command.name))];
	});

	createEffect(
		on(
			() => props.chat.sessionId() ?? "",
			(session) => {
				aiChatDraft.activate(session);
				setNotice(null);
			},
		),
	);
	const stageImages = async (files: File[]): Promise<string | null> => {
		const ownsDraft = aiChatDraft.captureOwnership();
		try {
			// An unstarted conversation has no capabilities yet, not an image refusal.
			const startedSession = await props.chat.ensureStarted();
			for (const file of files) {
				if (!ownsDraft(startedSession ?? "")) return null;
				const error = await aiChatDraft.stageImage(file, props.chat.capabilities()?.promptImage === true);
				if (!ownsDraft(startedSession ?? "")) return null;
				if (error) return error;
			}
			return null;
		} catch (error) {
			return error instanceof Error ? error.message : String(error);
		}
	};

	const attachFiles = async (files: File[]) => {
		if (!files.length || uploading()) return;
		setNotice(null);
		const ownsDraft = aiChatDraft.captureOwnership();
		let session = props.chat.sessionId() ?? "";
		const stillOwnsDraft = () => ownsDraft(session) && (props.chat.sessionId() ?? "") === session;
		const notices: string[] = [];
		setUploading(true);
		try {
			const startedSession = await props.chat.ensureStarted();
			session ||= startedSession ?? "";
			if (!stillOwnsDraft()) return;
			const connectionId = props.chat.connectionId();
			if (!connectionId || !startedSession || startedSession !== session) throw new Error("AI Chat is not connected");
			for (const file of files) {
				if (!stillOwnsDraft() || props.chat.connectionId() !== connectionId) break;
				try {
					if (file.type.startsWith("image/")) {
						const error = await aiChatDraft.stageImage(file, props.chat.capabilities()?.promptImage === true);
						if (error) notices.push(`${file.name}: ${error}`);
					} else {
						const receipt = await uploadAttachment(file, { kind: "acp", id: connectionId, session });
						if (!stillOwnsDraft()) return;
						aiChatDraft.stageFile({ name: file.name, path: receipt.path });
						if (receipt.notice) notices.push(`${file.name}: ${receipt.notice}`);
					}
				} catch (error) {
					notices.push(`${file.name}: ${error instanceof Error ? error.message : String(error)}`);
				}
				if (stillOwnsDraft()) setNotice(notices.length ? notices.join("\n") : null);
			}
		} catch (error) {
			if (stillOwnsDraft()) setNotice(error instanceof Error ? error.message : String(error));
		} finally {
			setUploading(false);
		}
	};

	createEffect(
		on(
			() => props.sharedFile,
			(shared) => {
				if (!shared) return;
				props.onSharedFileConsumed?.();
				void attachFiles([shared]);
			},
		),
	);

	const paste = (event: ClipboardEvent, input: ComposeEditor) => {
		const files = pastedImageFiles(event);
		if (files.length) {
			event.preventDefault();
			setNotice(null);
			void stageImages(files).then((error) => {
				if (error) setNotice(error);
			});
			return;
		}
		const value = event.clipboardData?.getData("text/plain") ?? "";
		const spaced = props.mobileAttachments ? spacedUrlPaste(value, input.value.charAt(input.selectionEnd)) : null;
		let cursor = aiChatDraft.stageTextPaste(spaced ?? value, input.selectionStart, input.selectionEnd);
		if (cursor === null) {
			if (spaced === null) return;
			input.setRangeText(spaced, input.selectionStart, input.selectionEnd, "end");
			cursor = input.selectionStart;
			aiChatDraft.set(input.value);
		}
		event.preventDefault();
		queueMicrotask(() => input.setSelectionRange(cursor!, cursor!));
	};
	const sending = createChatSendPort({
		busy: props.chat.busy,
		canSteer: () => !!props.chat.canSteer?.(),
		blocked: () => !!props.sendBlocked || !!props.chat.compacting?.() || resettingContext(),
		notice,
		cancel: props.chat.cancel,
		sendingPrompts: props.chat.sendingPrompts,
		queue: props.chat.queue,
		steer: async () => {
			setNotice(null);
			await (props.onSend ?? props.chat.send)(
				aiChatDraft.expandedText(),
				aiChatDraft.images().map((image) => image.block),
				aiChatDraft.files(),
				true,
			);
		},
		send: async () => {
			setNotice(null);
			await (props.onSend ?? props.chat.send)(
				aiChatDraft.expandedText(),
				aiChatDraft.images().map((image) => image.block),
				aiChatDraft.files(),
			);
		},
	});
	const port: ComposePort = {
		focus: {
			requested: () => props.chat.phase() === "live" && aiChatDraft.focusRequested() === props.chat.sessionId(),
			consume: aiChatDraft.consumeFocus,
		},
		draft: () => aiChatDraft,
		identity: () => props.chat.sessionId() ?? "",
		...sending,
		commands,
		dictation: { sessionId: () => props.chat.sessionId() ?? null },
		attachments: {
			pick: (files) => attachFiles(files),
			paste,
			pending: uploading,
			items: () => [
				...aiChatDraft
					.images()
					.map((image) => ({ name: "Pasted image", src: image.src, remove: () => aiChatDraft.removeImage(image) })),
				...aiChatDraft.files().map((file) => ({ name: file.name, remove: () => aiChatDraft.removeFile(file) })),
			],
		},

		storageError: aiChatDraft.storageError,
		repository: {
			path: props.chat.operatingRepo,
			pinned: () => !!props.chat.pinnedRepo?.(),
			toggle: props.chat.toggleRepoPin,
			enabled: () => !!props.chat.sessionId(),
		},
		context: {
			available: () => !!props.chat.sessionId(),
			usage: props.chat.usage,
			open: contextOpen,
			setOpen: setContextOpen,
			reset: () => commands().find((command) => command.name === "clear"),
			compact: () => (props.chat.connectionId?.() ? compactCommand(props.chat) : undefined),
		},
		settings: {
			summary: () => sessionSummary(props.chat),
			open: props.onSessionSettings,
			enabled: () => sessionSelectOptions(props.chat).length > 0,
			unavailable: () => props.chat.configFailure?.() ?? SESSION_SETTINGS_UNAVAILABLE,
		},
	};
	return port;
}
