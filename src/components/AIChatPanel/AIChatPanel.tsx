import { emitTo } from "@tauri-apps/api/event";
import {
	type Component,
	createEffect,
	createMemo,
	createSignal,
	For,
	onCleanup,
	onMount,
	Show,
	untrack,
} from "solid-js";
import { useAgentDetection } from "../../hooks/useAgentDetection";
import { invoke } from "../../invoke";
import { stopChatVoice } from "../../services/chatVoice";
import { startEgoLogin } from "../../services/egoLogin";
import { acpStore } from "../../stores/acp";
import { acpTranscript } from "../../stores/acpTranscript";
import { aiChatRequestNavigation } from "../../stores/aiChatRequestNavigation";
import { appLogger } from "../../stores/appLogger";
import { settingsStore } from "../../stores/settings";
import { terminalsStore } from "../../stores/terminals";
import { toastsStore } from "../../stores/toasts";
import { uiStore } from "../../stores/ui";
import { isTauri } from "../../transport";
import { cx } from "../../utils";
import { isBackendVersionMismatch } from "../../utils/backendMismatch";
import { navigateToTerminal } from "../../utils/navigateToTerminal";
import { openFileLinkHere, resolveFileLink } from "../../utils/openFileLink";
import { trackPanelWidth } from "../../utils/trackPanelWidth";
import { SETTINGS_SECTION_EGO } from "../SettingsPanel/sections";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import { PanelResizeHandle } from "../ui/PanelResizeHandle";
import { PanelWindowControls } from "../ui/PanelWindowControls";
import s from "./AIChatPanel.module.css";
import { ChatTabStrip } from "./ChatTabStrip";
import { Composer } from "./Composer";
import { aiChatDraft } from "./draft";
import { modelProvider } from "./EgoRenewOffer";
import { Interactions, InterventionReceipts, LinkedRequestStatus } from "./Interactions";
import { NewConversationDialog } from "./NewConversationDialog";
import { RemoteInteractions } from "./RemoteInteractions";
import { conversationLabel, SessionControls, SessionSettingsDialog } from "./SessionControls";
import { SetupChecklist } from "./SetupChecklist";
import { Transcript, type TranscriptSearchRef } from "./Transcript";
import { openChatTableDocument } from "./tableDocument";
import { createAcpChat } from "./useAcpChat";

const tabActivityLabel = { busy: "Working…", awaiting: "Waiting for input", idle: "Idle" };

const isPanelMode = () => new URLSearchParams(window.location.search).get("mode") === "panel";

export interface AIChatPanelProps {
	visible: boolean;
	onClose: () => void;
	onOpenSettings?: (tab: string, section?: string) => void;
	/** The repository on screen: a hint sent with each prompt, not the chat's scope. */
	repoPath: string | null;
	/** Effective filesystem root — the worktree path when on a linked worktree. */
	fsRoot?: string | null;
}

/**
 * AI Chat, running on ego over ACP.
 *
 * One chat for the whole app, across repositories: switching repository keeps
 * the same tabs and conversation and starts nothing, and ego is launched by the
 * panel opening. It does not bind to a terminal, and there is no per-terminal
 * lock: a turn ego runs outlives any tab and may touch files no tab is showing.
 * The panel is a control plane over an agent that lives outside it — see
 * `docs/user-guide/ai-chat.md`.
 *
 * Nothing in here interprets a frame or holds a cursor. `acpTranscript` folds
 * the stream into something a person reads, `acpStore` holds what is true about
 * the connection, and `createAcpChat` owns which of those this panel is looking
 * at.
 */
export const AIChatPanel: Component<AIChatPanelProps> = (props) => {
	// The worktree path where there is one: the hint names the files the user is
	// looking at, not the repository's main checkout.
	const viewed = createMemo(() => props.fsRoot || props.repoPath || null);
	const chat = createAcpChat(viewed, () => props.visible);
	const [openedRequest, setOpenedRequest] = createSignal<ReturnType<typeof aiChatRequestNavigation.target>>();
	createEffect(() => {
		const request = aiChatRequestNavigation.target();
		if (!request || !props.visible) return;
		if (untrack(() => chat.sessionId() === request.sessionId && !!chat.connectionId())) {
			setOpenedRequest(request);
			return;
		}
		void chat.selectSession(request.sessionId, true, false).finally(() => setOpenedRequest(request));
	});
	const focusRequest = () => {
		const request = aiChatRequestNavigation.target();
		return request?.sessionId === chat.sessionId() ? request?.requestId : undefined;
	};
	const requestReceipt = () => {
		const connection = chat.connectionId();
		const request = focusRequest();
		return connection && request ? acpStore.answeredRequest(connection, request) : undefined;
	};
	// Detaching transfers the view, not the audio binding. Only the last view
	// closing revokes hands-free, whether it was docked or in its own window.
	let hadView = false;
	createEffect(() => {
		const open = props.visible || uiStore.isDetached("ai-chat");
		if (hadView && !open) void stopChatVoice();
		hadView = open;
	});

	// The orchestrator unmounts the docked panel when it closes or detaches.
	onCleanup(() => {
		if (!uiStore.isDetached("ai-chat")) void stopChatVoice();
	});

	const [newOptionsOpen, setNewOptionsOpen] = createSignal(false);
	const [renamingTab, setRenamingTab] = createSignal<string>();
	const [sessionSettingsOpen, setSessionSettingsOpen] = createSignal(false);
	// Toasts keep clear of this panel's rendered width (see ToastContainer).
	let panelEl!: HTMLDivElement;
	onMount(() => onCleanup(trackPanelWidth(panelEl, (width) => uiStore.setAiChatPanelMeasuredWidth(width))));
	createEffect(() => aiChatDraft.activate(chat.sessionId() ?? ""));
	const selectedGoal = () => {
		const session = chat.sessionId();
		return session ? acpTranscript.goal(session) : null;
	};
	const [hiddenGoals, setHiddenGoals] = createSignal<Record<string, string>>({});
	const goalHidden = () => hiddenGoals()[chat.sessionId() ?? ""] === selectedGoal()?.goalId;
	let composerInput: import("../shared/composeControlLogic").ComposeEditor | undefined;
	let transcriptSearch: TranscriptSearchRef | undefined;
	let scrollTranscriptToBottom: (() => void) | undefined;
	const send: typeof chat.send = (...args) => {
		scrollTranscriptToBottom?.();
		return chat.send(...args);
	};
	const claimFocus = (event: MouseEvent) => {
		if (event.button !== 0 || !(event.target instanceof Element)) return;
		// Controls keep their own focus, including buttons that macOS does not
		// focus on click. A transcript selection must stay selected for copying.
		const control = event.target.closest<HTMLElement>(
			"button, a[href], input, textarea, select, [contenteditable], [tabindex]",
		);
		if (control && control !== panelEl && control.getAttribute("aria-label") !== "Chat transcript") {
			control.focus({ preventScroll: true });
			return;
		}
		if (!window.getSelection()?.isCollapsed) return;
		(composerInput?.view.contentDOM ?? panelEl).focus({ preventScroll: true });
	};
	const keyDown = (event: KeyboardEvent) => {
		if (event.key === "Escape" && !event.defaultPrevented && !event.metaKey && !event.ctrlKey && !event.altKey) {
			const searchClosed = transcriptSearch?.close();
			if (!searchClosed && !chat.busy()) return;
			event.preventDefault();
			event.stopPropagation();
			if (!searchClosed) void chat.cancel();
			return;
		}
		if (
			!event.defaultPrevented &&
			!event.isComposing &&
			!event.metaKey &&
			!event.ctrlKey &&
			!event.altKey &&
			Array.from(event.key).length === 1 &&
			event.target instanceof Element &&
			window.getSelection()?.isCollapsed !== false
		) {
			const control = event.target.closest(
				"button, a[href], input, textarea, select, [contenteditable], [role], [tabindex]",
			);
			if (!control || control === panelEl || control.getAttribute("aria-label") === "Chat transcript") {
				const composer = composerInput;
				if (composer?.isConnected && !composer.view.state.readOnly) {
					event.preventDefault();
					composer.view.contentDOM.focus({ preventScroll: true });
					composer.setRangeText(event.key, composer.selectionStart, composer.selectionEnd, "end");
					return;
				}
			}
		}
		if (!(event.metaKey || event.ctrlKey) || event.shiftKey) return;
		const key = event.key.toLowerCase();
		if (key === "t" && (isTauri() || event.altKey)) {
			event.preventDefault();
			event.stopPropagation();
			void chat.startSession();
		} else if (key === "w" && (isTauri() || event.altKey) && chat.sessionId()) {
			event.preventDefault();
			event.stopPropagation();
			void chat.closeTab(chat.sessionId() as string);
		}
	};
	const openFile = async (href: string) => {
		const cwd = chat.root() ?? viewed();
		if (!cwd) return false;
		try {
			const target = await resolveFileLink(cwd, href);
			if (!target) return false;
			if (!(isPanelMode() && isTauri())) {
				openFileLinkHere(target);
				return true;
			}
			await emitTo("main", "panel-action", {
				panelId: "ai-chat",
				action: target.isDirectory ? "open-directory" : "open-file",
				data: target.isDirectory
					? { path: target.absolutePath }
					: {
							path: target.absolutePath,
							...(target.line ? { line: target.line } : {}),
							...(target.col ? { col: target.col } : {}),
						},
			});
			await invoke("focus_main_window");
			return true;
		} catch (error) {
			appLogger.error("ai-chat", "Failed to resolve file link", error);
			return false;
		}
	};

	const detection = useAgentDetection();
	createEffect(() => {
		if (props.visible && chat.phase() === "unconfigured") void detection.detectAll();
	});
	const detectedEgo = () => detection.getDetection("ego")?.path?.trim();

	const configureEgo = async () => {
		if (isPanelMode() && isTauri()) {
			await emitTo("main", "panel-action", { panelId: "ai-chat", action: "configure-ego", data: {} });
			await invoke("focus_main_window");
		} else props.onOpenSettings?.("general", SETTINGS_SECTION_EGO);
	};

	/** Provider login and model selection live in Settings > AI Chat; TUIC collects no secret. */
	const configureProvider = async () => {
		if (isPanelMode() && isTauri()) {
			await emitTo("main", "panel-action", { panelId: "ai-chat", action: "configure-ai-chat", data: {} });
			await invoke("focus_main_window");
		} else props.onOpenSettings?.("ai-chat");
	};

	const emptyMessage = () => {
		switch (chat.phase()) {
			case "unconfigured":
				return "AI Chat is inactive because the ego executable is not configured.";
			case "starting":
				return "Connecting conversation…";
			case "failed":
				return isBackendVersionMismatch(chat.error())
					? "The running backend must be restarted before this conversation can be used."
					: "The conversation could not be opened. Use Retry to try again.";
			default:
				if (chat.phase() === "ready" && chat.sessionId())
					return "Conversation disconnected. Send a message to reconnect.";
				return "Ask ego about any repository. The one on screen is sent as context.";
		}
	};

	return (
		<div
			id="ai-chat-panel"
			ref={panelEl}
			class={cx(s.panel, !props.visible && s.hidden)}
			data-focus-target="ai-chat"
			tabIndex={-1}
			onClick={claimFocus}
			onKeyDown={keyDown}
		>
			<PanelResizeHandle panelId="ai-chat-panel" minWidth={300} maxWidth={700} />

			<div class={s.tidyHeader}>
				<SessionControls
					chat={chat}
					detached={isPanelMode()}
					onSessionSettings={() => setSessionSettingsOpen(true)}
					onNewOptions={() => {
						chat.clearError();
						setNewOptionsOpen(true);
					}}
				/>
				<div class={s.headerActions}>
					<PanelWindowControls
						panelId="ai-chat"
						mode={isPanelMode() ? "detached" : "inline"}
						onInlineClose={props.onClose}
					/>
				</div>
			</div>
			<Show when={chat.connectionId() && chat.capabilities()?.authentication === "needs_login"}>
				<div class={s.frozenBanner} role="status">
					This agent needs a login. Sign in outside TUIC.
				</div>
			</Show>
			<Show when={chat.capabilities()?.mcpMissingSessionId}>
				<div role="alert">
					Some MCP requests were refused because the adapter omitted sessionId; the host grant was not expanded.
				</div>
			</Show>
			{/* Shown before ego runs too: "+" is one of the two ways a chat starts. */}
			<Show when={chat.tabs().length > 1}>
				<ChatTabStrip active={chat.sessionId()}>
					<For each={chat.tabs()}>
						{(session) => {
							const label = () =>
								chat.tabTitle(session) ??
								conversationLabel(
									chat.sessions().find((item) => item.sessionId === session) ?? { sessionId: session },
									Infinity,
								);
							const activity = createMemo(() => chat.tabActivity(session));
							const status = () => {
								const current = activity();
								return current ? tabActivityLabel[current] : "Not connected";
							};
							const finishRename = (value?: string, restoreFocus = false) => {
								if (renamingTab() !== session) return;
								if (value !== undefined) chat.renameTab(session, value);
								setRenamingTab(undefined);
								if (restoreFocus) queueMicrotask(() => tabButton?.focus());
							};
							let tabButton: HTMLButtonElement | undefined;
							return (
								<div
									class={cx(s.chatTab, chat.sessionId() === session && s.chatTabActive)}
									onAuxClick={(event) => {
										if (event.button !== 1) return;
										event.preventDefault();
										event.stopPropagation();
										void chat.closeTab(session);
									}}
								>
									<Show
										when={renamingTab() === session}
										fallback={
											<Button
												ref={(el) => {
													tabButton = el;
												}}
												class={s.chatTabButton}
												type="button"
												variant="ghost"
												role="tab"
												data-chat-session={session}
												title={`${label()} — ${status()}`}
												aria-label={`${label()} — ${status()}`}
												aria-selected={chat.sessionId() === session}
												onClick={(event) => {
													if (event.detail < 2) void chat.selectSession(session);
												}}
												onDblClick={() => setRenamingTab(session)}
												onKeyDown={(event) => {
													if (event.key !== "F2") return;
													event.preventDefault();
													setRenamingTab(session);
												}}
											>
												<span class={s.chatTabIndicator} data-activity={activity()} aria-hidden="true" />
												<span class={s.chatTabTitle}>{label()}</span>
											</Button>
										}
									>
										<Input
											class={s.chatTabInput}
											aria-label="Rename chat tab"
											value={label()}
											ref={(el) =>
												queueMicrotask(() => {
													if (el.isConnected) {
														el.focus();
														el.select();
													}
												})
											}
											onBlur={(event) => finishRename(event.currentTarget.value)}
											onKeyDown={(event) => {
												if (event.isComposing || (event.key !== "Enter" && event.key !== "Escape")) return;
												event.preventDefault();
												event.stopPropagation();
												finishRename(event.key === "Enter" ? event.currentTarget.value : undefined, true);
											}}
										/>
									</Show>
									<Button
										type="button"
										variant="ghost"
										shape="icon"
										aria-label={`Close chat tab ${session}`}
										onClick={() => void chat.closeTab(session)}
									>
										<svg width="12" height="12" viewBox="0 0 12 12" fill="currentColor" aria-hidden="true">
											<path d="M2.8 2l3.2 3.2L9.2 2l.8.8L6.8 6l3.2 3.2-.8.8L6 6.8 2.8 10l-.8-.8L5.2 6 2 2.8z" />
										</svg>
									</Button>
								</div>
							);
						}}
					</For>
				</ChatTabStrip>
			</Show>
			<Show when={newOptionsOpen()}>
				<NewConversationDialog chat={chat} onClose={() => setNewOptionsOpen(false)} />
			</Show>

			{/* A gap is not a transport hiccup: the journal no longer holds the
			    sequence this window asked for. The client resyncs on its own and
			    marks the hole in the transcript; this banner stays only while that
			    runs, or when it failed and a fresh process replaying the history
			    is the recovery left. */}
			<Show when={chat.gap()}>
				{(gap) => (
					<div class={s.errorBanner}>
						<span class={s.errorText}>Missed part of this conversation: {gap().message}</span>
						<Button type="button" variant="danger" class={s.retryBtn} onClick={() => void chat.recover()}>
							Recover
						</Button>
					</div>
				)}
			</Show>

			{/* The turn settles only when the agent confirms the stop. Reconnect is
			    the existing recovery: it reopens this same conversation on a fresh
			    agent process, keeps the draft and sends nothing. */}
			<Show when={chat.stopping?.()}>
				<div class={s.errorBanner} role="status">
					<span class={s.errorText}>
						Waiting for the agent to confirm the stop. If it never does, Reconnect reopens this conversation and keeps
						your draft; it also ends turns running in other windows on this connection.
					</span>
					<Button type="button" variant="danger" class={s.retryBtn} onClick={() => void chat.recover()}>
						Reconnect
					</Button>
				</div>
			</Show>

			<Show when={chat.error()}>
				{(message) => (
					<div class={s.errorBanner}>
						<span class={s.errorText}>{message()}</span>
						<Show when={!isBackendVersionMismatch(message())}>
							<Button type="button" variant="danger" class={s.retryBtn} onClick={() => void chat.recover()}>
								Retry
							</Button>
						</Show>
					</div>
				)}
			</Show>

			{/* A connection that is up but has nobody reading its journal is not a
			    live panel. Say so rather than showing a conversation that has
			    quietly stopped moving. */}
			<Show when={chat.phase() === "live" && !chat.isStreaming()}>
				<div class={s.frozenBanner}>Not receiving updates.</div>
			</Show>

			<Show when={chat.phase() === "starting"}>
				<div class={s.frozenBanner} role="status">
					Connecting conversation…
				</div>
			</Show>

			<Show when={selectedGoal()}>
				{(goal) => (
					<div class={cx(s.frozenBanner, s.goalBanner)}>
						<Show
							when={!goalHidden()}
							fallback={<span>Goal · {goal().goalState === "active" ? goal().goalStatus : goal().goalState}</span>}
						>
							<div class={s.goalDetails} role="status" aria-label="Goal">
								<strong>Goal · {goal().goalState === "active" ? goal().goalStatus : goal().goalState}:</strong>{" "}
								{goal().objective}
								<Show when={goal().goalStop}>{(reason) => <> — {reason()}</>}</Show>
							</div>
						</Show>
						<Button
							type="button"
							variant="ghost"
							size="compact"
							aria-expanded={!goalHidden()}
							onClick={() => {
								const session = chat.sessionId();
								if (session) setHiddenGoals((hidden) => ({ ...hidden, [session]: goalHidden() ? "" : goal().goalId }));
							}}
						>
							{goalHidden() ? "Show goal" : "Hide goal"}
						</Button>
					</div>
				)}
			</Show>

			<Transcript
				commands={chat.availableCommands}
				egoProvider={() => modelProvider(chat.configOptions())}
				onSetupProvider={() =>
					void configureProvider().catch((error) =>
						appLogger.error("ai-chat", "Failed to open AI Chat settings", error),
					)
				}
				fontSize={terminalsStore.getActive()?.fontSize}
				onSearchRef={(ref) => {
					transcriptSearch = ref;
				}}
				canForkAtMessage={() => chat.capabilities()?.forkAtMessage === true}
				onFork={(messageId) => void chat.fork(messageId)}
				onQuote={(quoted) => {
					const session = chat.sessionId();
					if (session) aiChatDraft.insertReference(session, quoted);
				}}
				observeToolDuration={false}
				terminal={chat.terminal}
				onCancelToolCall={(toolCallId) => void chat.cancelToolCall(toolCallId)}
				conversationId={chat.sessionId()}
				entries={chat.entries}
				onRegisterScrollToBottom={(scroll) => {
					scrollTranscriptToBottom = scroll;
				}}
				reasoning={chat.reasoning}
				messageActions={chat.messageActions}
				busy={chat.busy}
				working={chat.working}
				busyLabel={chat.workingLabel?.()}
				retry={chat.retry}
				retryAction={{
					run: chat.retryProvider,
					available: chat.canRetryProvider,
					disabled: chat.retryProviderDisabled,
				}}
				muteIntermediate={settingsStore.state.chatMuteIntermediateText}
				emptyMessage={emptyMessage()}
				setup={
					!acpTranscript.hasSuccessfulReply() &&
					chat.phase() !== "failed" &&
					props.visible && (
						<SetupChecklist
							active
							executable={settingsStore.state.egoExecutable.trim()}
							configureEgo={() => {
								void configureEgo().catch((error) => appLogger.error("ai-chat", "Failed to open ego settings", error));
							}}
							chooseProvider={() =>
								void configureProvider().catch((error) =>
									appLogger.error("ai-chat", "Failed to open AI Chat settings", error),
								)
							}
							signIn={(provider, done) => {
								if (isPanelMode() && isTauri()) {
									void configureProvider().catch((error) =>
										appLogger.error("ai-chat", "Failed to open AI Chat settings", error),
									);
									return;
								}
								try {
									startEgoLogin(provider, done);
									props.onClose();
								} catch (error) {
									toastsStore.add("ego login", String(error), "error");
								}
							}}
						/>
					)
				}
				onSuggestion={(text) => void send(text)}
				suggestionReceipt={chat.suggestedReply}
				chooseSuggestion={(offer, text) => chat.chooseSuggestedReply(offer, text, isTauri() ? "desktop" : "browser")}
				onOpenFile={openFile}
				resultFileWorkspaceRoot={chat.root() ?? undefined}
				onOpenTable={(source) => {
					if (isPanelMode() && isTauri()) {
						void emitTo("main", "panel-action", { panelId: "ai-chat", action: "open-table", data: { source } })
							.then(() => invoke("focus_main_window"))
							.catch((error) => appLogger.error("ai-chat", "Failed to open table document", error));
					} else openChatTableDocument(source);
				}}
				onNoticeAction={(action) => {
					if (action.kind === "open_result") void openFile(action.path);
				}}
				onClear={() => {
					const session = chat.sessionId();
					if (!session) {
						toastsStore.add("Nothing to clear", "No conversation view is open.", "info");
						return;
					}
					acpTranscript.clear(session);
					toastsStore.add(
						"Conversation view cleared",
						"Saved history and agent context are unchanged. Reopening the conversation restores its history.",
						"info",
					);
				}}
			>
				<RemoteInteractions />
				<LinkedRequestStatus
					receipt={requestReceipt()}
					unavailable={
						!!focusRequest() &&
						openedRequest() === aiChatRequestNavigation.target() &&
						!chat.interactions().some((request) => request.requestId === focusRequest())
					}
				/>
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
						if (kind === "preview") return openFile(target);
						const id = terminalsStore.getTerminalForSession(target);
						if (!id) return false;
						navigateToTerminal(id);
						return true;
					}}
					interactions={chat.interactions}
					onPermission={(requestId, optionId) => void chat.answerPermission(requestId, optionId)}
					onPermissionDismissed={(requestId) => void chat.cancelPermission(requestId)}
					onElicitationAccepted={(requestId, content) =>
						void chat.answerElicitation(requestId, { action: "accept", content })
					}
					onElicitationDeclined={(requestId) => void chat.answerElicitation(requestId, { action: "decline" })}
					onElicitationCancelled={(requestId) => void chat.answerElicitation(requestId, { action: "cancel" })}
				/>
			</Transcript>

			<Show when={chat.phase() === "unconfigured"}>
				<Show when={detectedEgo()}>
					{(path) => (
						<div class={s.detectedEgo}>
							<span>
								Detected ego: <code>{path()}</code>
							</span>
							<Button
								type="button"
								variant="primary"
								onClick={() => {
									if (!settingsStore.isAcpConfigured()) settingsStore.setEgoExecutable(path());
								}}
							>
								Use this
							</Button>
						</div>
					)}
				</Show>
				<Show when={acpTranscript.hasSuccessfulReply()}>
					<div class={s.setupActions}>
						<Button
							type="button"
							variant="primary"
							onClick={() =>
								void configureEgo().catch((error) => appLogger.error("ai-chat", "Failed to open ego settings", error))
							}
						>
							Configure ego
						</Button>
					</div>
				</Show>
			</Show>

			<Show when={chat.phase() !== "unconfigured"}>
				<Composer
					editorRef={(input) => {
						composerInput = input;
					}}
					chat={chat}
					onSend={send}
					sendBlocked={chat.phase() === "starting"}
					onSessionSettings={() => setSessionSettingsOpen(true)}
				/>
			</Show>
			<Show when={sessionSettingsOpen()}>
				<SessionSettingsDialog chat={chat} onClose={() => setSessionSettingsOpen(false)} />
			</Show>
		</div>
	);
};

export default AIChatPanel;
