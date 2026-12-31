import { createEffect, createSignal, For, type JSX, onMount, Show } from "solid-js";
import { Composer } from "../../components/AIChatPanel/Composer";
import { chatErrorView } from "../../components/AIChatPanel/chatError";
import { aiChatDraft } from "../../components/AIChatPanel/draft";
import { Interactions, InterventionReceipts, LinkedRequestStatus } from "../../components/AIChatPanel/Interactions";
import { conversationLabel, SessionSettingsDialog } from "../../components/AIChatPanel/SessionControls";
import { SetupChecklist } from "../../components/AIChatPanel/SetupChecklist";
import { Transcript } from "../../components/AIChatPanel/Transcript";
import { type AcpChat, createAcpChat } from "../../components/AIChatPanel/useAcpChat";
import { BotWorkspace } from "../../components/Bots/BotWorkspace";
import { Button } from "../../components/ui";
import { ContentRenderer } from "../../components/ui/ContentRenderer";
import { Select } from "../../components/ui/Select";
import { acpStore } from "../../stores/acp";
import { acpTranscript } from "../../stores/acpTranscript";
import { appLogger } from "../../stores/appLogger";
import { registerModal } from "../../stores/modalStack";
import { settingsStore } from "../../stores/settings";
import type { AcpHostRequestId } from "../../types/acp";
import { writeClipboard } from "../../utils/clipboard";
import { resolveFileLink } from "../../utils/openFileLink";
import { mobileChatReadingStyle } from "../mobileFontSize";
import styles from "./MobileChatScreen.module.css";

interface MobileChatScreenProps {
	onBotConversationChange?: (active: boolean) => void;
	/** The Needs you chip for the header of a bot conversation. */
	needsYou?: JSX.Element;
	retainChat?: (create: (active: () => boolean) => AcpChat) => AcpChat;
	recoveryRevision?: number;
	onOpenFile?: (candidate: string, cwd: string) => void;
	onOpenTerminal?: (id: string) => boolean;
}

export function MobileChatScreen(props: MobileChatScreenProps) {
	const [linkedBot, setLinkedBot] = createSignal(new URLSearchParams(location.search).get("bot"));
	createEffect(() => props.onBotConversationChange?.(!!linkedBot()));
	const returnToChat = () => {
		const url = new URL(location.href);
		url.searchParams.delete("bot");
		history.replaceState(null, "", url);
		setLinkedBot(null);
	};
	return (
		<Show when={linkedBot()} fallback={<SessionChatScreen {...props} />}>
			{(botId) => (
				<div class={styles.screen}>
					<div class={styles.reading}>
						<BotWorkspace
							botId={botId()}
							onDeleted={returnToChat}
							onMobileBack={returnToChat}
							mobileNeedsYou={props.needsYou}
						/>
					</div>
				</div>
			)}
		</Show>
	);
}

function SessionChatScreen(props: MobileChatScreenProps) {
	const linkedRepository = new URLSearchParams(location.search).get("repo");
	const linkedSession = new URLSearchParams(location.search).get("session");
	const linkedRequest = new URLSearchParams(location.search).get("request");
	const [tableDocument, setTableDocument] = createSignal<string | null>(null);
	const [sharedFileError, setSharedFileError] = createSignal<string | null>(null);
	const [linkError, setLinkError] = createSignal<string | null>(null);
	const [sharedFile, setSharedFile] = createSignal<File | null>(null);
	const [sessionSettingsOpen, setSessionSettingsOpen] = createSignal(false);
	const createChat = (active: () => boolean) => createAcpChat(() => linkedRepository, active);
	const chat = props.retainChat ? props.retainChat(createChat) : createChat(() => true);
	const answering = new Set<AcpHostRequestId>();
	let linkHandled = false;
	const [linkOpened, setLinkOpened] = createSignal(false);
	const focusRequest = () => (chat.sessionId() === linkedSession ? (linkedRequest ?? undefined) : undefined);
	const answeredRequest = () => {
		const request = focusRequest();
		const connection = chat.connectionId();
		return connection && request ? acpStore.answeredRequest(connection, request) : undefined;
	};
	const requestMissing = () => {
		if (!linkedRequest || !linkOpened()) return false;
		if (chat.sessionId() !== linkedSession) return chat.phase() === "failed";
		if (answeredRequest() || chat.interactions().some((interaction) => interaction.requestId === linkedRequest))
			return false;
		if (chat.phase() === "failed") return true;
		const id = chat.connectionId();
		const snapshot = id ? acpStore.connection(id) : null;
		return !!id && !!snapshot && acpStore.cursor(id) >= snapshot.latestSequence;
	};
	const [settingsReady, setSettingsReady] = createSignal(false);
	createEffect(() => {
		props.recoveryRevision;
		if (!settingsReady())
			void settingsStore.hydrate({ notifyOnError: false }).then((loaded) => setSettingsReady(loaded !== false));
	});

	// The chat is global and ego starts on the first message, so a push link
	// selects its conversation at once; sending is what loads it.
	createEffect(() => {
		if (linkHandled || !linkedSession) return;
		if (chat.phase() === "unconfigured" || chat.phase() === "starting") return;
		linkHandled = true;
		if (linkedRequest) void chat.selectLinkedSession(linkedSession).finally(() => setLinkOpened(true));
		else if (chat.sessionId() !== linkedSession) void chat.selectSession(linkedSession);
	});

	onMount(() => {
		const sharedKey = new URLSearchParams(location.search).get("shared");
		if (sharedKey && /^[a-zA-Z0-9-]+$/.test(sharedKey)) {
			void (async () => {
				try {
					const cache = await caches.open("tuic-shell-v2");
					const key = `/_shared/${sharedKey}`;
					const response = await cache.match(key);
					if (!response) throw new Error("Shared file is no longer available.");
					const name = response.headers.get("x-file-name") || "shared-file";
					setSharedFile(
						new File([await response.blob()], name, {
							type: response.headers.get("content-type") || "application/octet-stream",
						}),
					);
					await cache.delete(key);
					const nextUrl = new URL(location.href);
					nextUrl.searchParams.delete("shared");
					history.replaceState(null, "", nextUrl);
				} catch (error) {
					setSharedFileError(error instanceof Error ? error.message : "Could not read shared file.");
				}
			})();
		}
	});

	async function answerOnce(requestId: AcpHostRequestId, action: () => Promise<void>): Promise<void> {
		if (answering.has(requestId)) return;
		answering.add(requestId);
		await action();
		if (chat.error()) answering.delete(requestId);
	}
	const openFile = (candidate: string) => {
		const cwd = chat.root();
		if (!cwd || !props.onOpenFile) {
			setLinkError("AI Chat workspace is unavailable right now.");
			return;
		}
		setLinkError(null);
		props.onOpenFile(candidate, cwd);
	};

	async function startNewChat(): Promise<void> {
		await chat.closeFailed();
		await chat.startSession();
	}

	return (
		<section class={styles.screen} aria-label="AI Chat">
			<header class={styles.header}>
				<strong>AI Chat</strong>
				<Show when={chat.phase() === "live"}>
					<Select
						aria-label="Conversation"
						value={chat.sessionId() ?? ""}
						onChange={(event) => void chat.selectSession(event.currentTarget.value)}
					>
						<Show when={chat.sessionId() && !chat.sessions().some((session) => session.sessionId === chat.sessionId())}>
							<option value={chat.sessionId()!} selected>
								{conversationLabel({ sessionId: chat.sessionId()! })}
							</option>
						</Show>
						<For each={chat.sessions()}>
							{(session) => (
								<option value={session.sessionId} selected={session.sessionId === chat.sessionId()}>
									{acpTranscript.title(session.sessionId) || session.title || session.sessionId}
								</option>
							)}
						</For>
					</Select>
					<Button
						variant="ghost"
						shape="icon"
						aria-label="New conversation"
						title="New conversation"
						onClick={() => void chat.startSession()}
					>
						<svg width="16" height="16" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
							<path d="M7 2h2v5h5v2H9v5H7V9H2V7h5V2Z" />
						</svg>
					</Button>
				</Show>
			</header>
			<Show when={sharedFileError()}>
				{(message) => (
					<div class={styles.banner} role="alert">
						{message()}
					</div>
				)}
			</Show>
			<Show when={linkError()}>
				{(message) => (
					<div class={styles.banner} role="alert">
						{message()}
					</div>
				)}
			</Show>
			<Show when={chat.gap()}>
				{(gap) => (
					<div class={styles.banner}>
						Missed part of this conversation: {gap().message}{" "}
						<Button variant="ghost" onClick={() => void chat.recover()}>
							Recover
						</Button>
					</div>
				)}
			</Show>

			<Show when={chat.error()}>
				{(message) => {
					const view = () => chatErrorView(message());
					return (
						<div class={styles.banner} role="alert">
							{view().text}{" "}
							<Show when={view().retryable}>
								<Button variant="ghost" onClick={() => void chat.recover()}>
									Retry
								</Button>
							</Show>
							<Show when={view().startNew}>
								<Button variant="ghost" onClick={() => void startNewChat()}>
									Start new chat
								</Button>
							</Show>
						</div>
					);
				}}
			</Show>
			<Show when={chat.phase() === "live" && !chat.isStreaming()}>
				<div class={styles.banner}>Not receiving updates.</div>
			</Show>

			<div class={styles.reading} data-mobile-reading style={mobileChatReadingStyle()}>
				<Transcript
					mobile
					conversationId={chat.sessionId()}
					entries={chat.entries}
					commands={chat.availableCommands}
					reasoning={chat.reasoning}
					messageActions={chat.messageActions}
					muteIntermediate={settingsStore.state.chatMuteIntermediateText}
					busy={chat.busy}
					working={chat.working}
					busyLabel={chat.workingLabel?.()}
					retry={chat.retry}
					onOpenFile={openFile}
					resultFileWorkspaceRoot={chat.root() ?? undefined}
					observeToolDuration={false}
					onOpenTable={setTableDocument}
					onSuggestion={(text) => void chat.send(text)}
					suggestionReceipt={chat.suggestedReply}
					chooseSuggestion={
						chat.chooseSuggestedReply && ((offer, text) => chat.chooseSuggestedReply(offer, text, "phone"))
					}
					onQuote={(quoted) => {
						const session = chat.sessionId();
						if (session) aiChatDraft.insertReference(session, quoted);
					}}
					setup={
						settingsReady() &&
						!acpTranscript.hasSuccessfulReply() && (
							<SetupChecklist active executable={settingsStore.state.egoExecutable.trim()} />
						)
					}
					emptyMessage={
						!settingsReady()
							? "Chat settings are unavailable. Waiting for the server…"
							: chat.phase() === "unconfigured"
								? "Configure ego in desktop Settings to start a conversation."
								: "Ask ego about any repository."
					}
				>
					<LinkedRequestStatus receipt={answeredRequest()} unavailable={requestMissing()} />
					<InterventionReceipts
						receipts={(() => {
							const connection = chat.connectionId();
							const session = chat.sessionId();
							return connection && session ? acpStore.interventionReceipts(connection, session) : [];
						})()}
						except={focusRequest()}
					/>
					<Interactions
						focusRequestId={focusRequest()}
						interventionWasOpened={(id) => chat.interventionsOpened?.().has(id) ?? false}
						onInterventionOpened={chat.markInterventionOpened}
						onOpenIntervention={async ({ kind, target }) => {
							if (kind === "terminal") return props.onOpenTerminal?.(target) ?? false;
							const root = chat.root();
							if (!root || !props.onOpenFile || !(await resolveFileLink(root, target))) return false;
							openFile(target);
							return true;
						}}
						interactions={chat.interactions}
						onPermission={(requestId, optionId) =>
							void answerOnce(requestId, () => chat.answerPermission(requestId, optionId, "phone"))
						}
						onPermissionDismissed={(requestId) =>
							void answerOnce(requestId, () => chat.cancelPermission(requestId, "phone"))
						}
						onElicitationAccepted={(requestId, content) =>
							void answerOnce(requestId, () =>
								chat.answerElicitation(requestId, { action: "accept", content }, "phone"),
							)
						}
						onElicitationDeclined={(requestId) =>
							void answerOnce(requestId, () => chat.answerElicitation(requestId, { action: "decline" }, "phone"))
						}
						onElicitationCancelled={(requestId) =>
							void answerOnce(requestId, () => chat.answerElicitation(requestId, { action: "cancel" }, "phone"))
						}
					/>
				</Transcript>
			</div>
			<Show when={chat.phase() !== "unconfigured" && chat.phase() !== "starting"}>
				<Composer
					chat={chat}
					mobileAttachments
					sharedFile={sharedFile()}
					onSharedFileConsumed={() => setSharedFile(null)}
					onSessionSettings={() => setSessionSettingsOpen(true)}
				/>
			</Show>
			<Show when={sessionSettingsOpen()}>
				<SessionSettingsDialog chat={chat} onClose={() => setSessionSettingsOpen(false)} />
			</Show>
			<Show when={tableDocument()}>
				{(source) => {
					registerModal(() => setTableDocument(null));
					return (
						<section class={styles.tableDocument} role="dialog" aria-modal="true" aria-label="AI Chat table">
							<header class={styles.header}>
								<strong>AI Chat table</strong>
								<Button variant="ghost" onClick={() => setTableDocument(null)}>
									Back to Chat
								</Button>
							</header>
							<ContentRenderer
								content={source()}
								tableActions={{
									copy: (text) =>
										void writeClipboard(text).catch((error) => appLogger.error("ai-chat", "Copy failed", error)),
								}}
							/>
						</section>
					);
				}}
			</Show>
		</section>
	);
}
