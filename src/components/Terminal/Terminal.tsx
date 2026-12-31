import {
	type Component,
	createEffect,
	createSignal,
	lazy,
	on,
	onCleanup,
	onMount,
	Show,
	Suspense,
	untrack,
} from "solid-js";
import { applySessionStateEvent, detectAgentForTerminal } from "../../hooks/useAgentPolling";
import { browserCreatedSessions } from "../../hooks/useAppInit";
import { usePty } from "../../hooks/usePty";
import { t } from "../../i18n";
import { invoke } from "../../invoke";
import { pluginRegistry } from "../../plugins/pluginRegistry";
import { agentConfigsForRepo, ensureAgentConfigsForRepo } from "../../stores/agentConfigs";
import { appLogger } from "../../stores/appLogger";
import { chatViewStore } from "../../stores/chatView";
import { notificationsStore } from "../../stores/notifications";
import { paneLayoutStore } from "../../stores/paneLayout";
import { rateLimitStore } from "../../stores/ratelimit";
import { settingsStore } from "../../stores/settings";
import { type AwaitingInputType, isShellState, terminalsStore } from "../../stores/terminals";
import { toastsStore } from "../../stores/toasts";
import { HttpRpcError, isTauri, subscribePty, type Unsubscribe } from "../../transport";
import { getSessionConnection } from "../../transportRuntime";
import { onClickKeyDown } from "../../utils/a11y";
import { writeClipboard } from "../../utils/clipboard";
import { takeDraft } from "../../utils/endedTabDrafts";
import { keyFor } from "../../utils/hotkey";
import { isPerfDebug } from "../../utils/perfDebug";
import { randomUuid } from "../../utils/randomId";
import { safeUnlisten } from "../../utils/safeUnlisten";
import { acceptResumeOffer, dismissResumeOffer, resumeOfferStartsNew } from "../../utils/savedTabs";
import { isSuspendingOrSuspended, resumeTerminal } from "../../utils/suspendTerminal";
import type { TranscriptSearchRef } from "../AIChatPanel/Transcript";
import { createSearchVisibility } from "../shared/SearchBar";
import { ContextualTip } from "../TipOfTheDay/ContextualTip";
import { LongRunTip } from "../TipOfTheDay/LongRunTip";
import { Button } from "../ui";
import { getAwaitingInputSound } from "./awaitingInputSound";
import CanvasTerminal, { type CanvasTerminalRef } from "./CanvasTerminal";
import { ComposeToggle } from "./ComposeToggle";
import { gridDimsForBox, snapLineHeight } from "./canvasTerminalUtils";
import { submitCompose } from "./composeSubmit";
import { focusIsInsideOwnInput } from "./focusGuards";
import { getSharedMetrics } from "./glyphCache";
import { handleIntentEvent, shouldApplyOscTitle } from "./intentTitle";
import { LastPromptBar } from "./LastPromptBar";
import s from "./Terminal.module.css";
import { ChatViewFallbackBanner, TerminalChatView, ViewModeToggle } from "./TerminalChatView";
import { TerminalSearch } from "./TerminalSearch";
import { queueTerminalScroll } from "./terminalScrollQueue";
import {
	isTerminalVisible,
	REATTACH_PHASE_INITIAL,
	type ReattachPhase,
	retryUntilSized,
	SIZE_RETRY_MAX_FRAMES,
	stepReattachPhase,
} from "./visibilityLifecycle";

const ComposePanel = lazy(() =>
	import("../ComposePanel/ComposePanel").then((module) => ({ default: module.ComposePanel })),
);

/** Structured events parsed by Rust OutputParser, received via pty-parsed-{sessionId} */
type ParsedEvent =
	| { type: "rate-limit"; pattern_name: string; matched_text: string; retry_after_ms: number | null }
	| { type: "status-line"; task_name: string; full_line: string; time_info: string | null; token_info: string | null }
	| { type: "progress"; state: number; value: number }
	| { type: "question"; prompt_text: string; confident: boolean }
	| { type: "question-cleared" }
	| { type: "choice-cleared" }
	| { type: "usage-limit"; percentage: number; limit_type: string }
	| { type: "usage-exhausted"; reset_time: string | null }
	| { type: "plan-file"; path: string }
	| { type: "user-input"; content: string; line: number }
	| { type: "api-error"; pattern_name: string; matched_text: string; error_kind: string }
	| { type: "tool-error"; matched_text: string }
	| { type: "intent"; text: string; title?: string }
	| { type: "suggest"; items: string[] }
	| { type: "slash-menu"; items: Array<{ command: string; description: string; highlighted: boolean }> }
	| {
			type: "choice-prompt";
			title: string;
			options: Array<{ key: string; label: string; highlighted: boolean; destructive: boolean; hint?: string }>;
			dismiss_key?: string;
			amend_key?: string;
	  }
	| { type: "active-subtasks"; count: number; task_type: string }
	| { type: "shell-state"; state: "busy" | "idle" }
	| { type: "agent-session-conflict"; matched_text: string; kind: "in-use" | "not-found" }
	| { type: "agent-block"; action: "start" | "end"; line: number; exit_code?: number };

export interface TerminalProps {
	onOpenSettings?: (tab?: string) => void;
	id: string;
	cwd?: string | null;
	onFocus?: (id: string) => void;
	onSessionExit?: (id: string) => void;
	/** Called when a file path is clicked in terminal output */
	onOpenFilePath?: (absolutePath: string, line?: number, col?: number) => void;
	/** When false, disables left-Option-as-Meta key sequences (macOS only). Default: true */
	metaHotkeys?: boolean;
	/** When true, terminal initializes immediately without requiring activeId match */
	alwaysVisible?: boolean;
	/** Mounted inside a split pane rather than in the flat terminal list. */
	paneHosted?: boolean;
	/** Called when the shell reports a working directory change via OSC 7 */
	onCwdChange?: (id: string, cwd: string) => void;
}

/** Strip common shell prompt patterns from a raw terminal line. */
export function stripPrompt(line: string): string {
	const sign = /^.*[$%#❯→>]\s/;
	// A row without a draft arrives trimmed: its sign ends the row, with no space after it.
	return line.replace(sign.test(line) ? sign : /^.*[$%#❯→>]$/, "").trimEnd();
}

/** Shell control flow pattern — titles containing these are cryptic scripts, not useful names */
const SHELL_SCRIPT_RE =
	/;|&&|\|\||\$\(|\bif\b|\bthen\b|\belse\b|\belif\b|\bfi\b|\bfor\b|\bwhile\b|\bdo\b|\bdone\b|\bcase\b|\besac\b/;

/** Clean an OSC 0/2 title: strip user@host prefix, env var assignments, and command args.
 *  Returns empty string if the title is only a user@host pattern (no useful info),
 *  or if it looks like a shell script (compound commands, control flow). */
export function cleanOscTitle(title: string): string {
	// Reject titles that look like shell scripts before any processing
	if (SHELL_SCRIPT_RE.test(title)) return "";

	// Strip leading spinner/symbol noise: *, middle dots, bullets, braille patterns,
	// dingbats, geometric shapes, and other non-alphanumeric decorators agents prepend.
	// The dingbat range starts at U+2713 (\u2713\u2714\u2715\u2716\u2717\u2718) rather than U+2720 so completion and
	// error indicators are stripped too \u2014 pi ends a turn with "\u2713 | \u03C0 | repo" and a failure
	// with "\u2717 | \u03C0 | repo", which would otherwise leak a status glyph into the tab name.
	let cleaned = title.replace(
		/^[\s*\u00B7\u2022\u2219\u22C5\u2027\u25A0-\u25FF\u2800-\u28FF\u2713-\u273F\u2580-\u259F]+/,
		"",
	);
	// Then drop the separator the indicator was attached to, so a status-prefixed title
	// (pi emits "\u2826 | \u03C0 | repo", "\u25CB | \u03C0 | repo", "\u2713 | \u03C0 | repo") does not leave a dangling
	// "| " once the animated glyph is gone.
	cleaned = cleaned.replace(/^[|\u2502\u00B7\-\u2013\u2014:]+\s*/, "");
	// Strip "user@host:" or bare "user@host" prefix
	cleaned = cleaned.replace(/^[^@\s]+@[^:\s]+(:\s*)?/, "");
	// Strip leading env var assignments (KEY=value pairs, including empty values)
	cleaned = cleaned.replace(/^(\s*\w+=\S*\s+)+/, "");
	cleaned = cleaned.trim();
	// Paths: shell is just reporting CWD (idle prompt) — not useful as a tab title
	// since the status bar already shows the full path. Return empty to keep original name.
	if (/^(\/|~|[A-Za-z]:[\\/]|\\\\)/.test(cleaned)) {
		return "";
	}
	// Strip flags and their values, keep command + subcommands (bare words before first flag)
	if (cleaned) {
		const words = cleaned.split(/\s+/);
		const kept: string[] = [];
		for (const w of words) {
			if (w.startsWith("-")) break;
			kept.push(w);
		}
		cleaned = kept.join(" ");
	}
	return cleaned;
}

/** The box the canvas grid fills: CanvasTerminal's own container once it is
 *  mounted, otherwise the content box of the pane, because its padding holds no
 *  cells. Measuring the padded pane gave the PTY one more row and column than the
 *  canvas draws; when that resize landed after the canvas's own, Claude kept the
 *  larger size with its last row and column off screen (story 2128-153a). */
function gridBox(container: HTMLElement): { width: number; height: number } {
	const canvasBox = container.querySelector<HTMLElement>("[data-terminal-container]");
	if (canvasBox) return canvasBox.getBoundingClientRect();
	const rect = container.getBoundingClientRect();
	const style = getComputedStyle(container);
	const px = (value: string) => Number.parseFloat(value) || 0;
	return {
		width: rect.width - px(style.paddingLeft) - px(style.paddingRight),
		height: rect.height - px(style.paddingTop) - px(style.paddingBottom),
	};
}

/** Get initial terminal dimensions from container size + font metrics.
 *
 *  Mirrors CanvasTerminal's remeasure EXACTLY — the same box (`gridBox`), the
 *  shared `gridDimsForBox` formula and the per-terminal font-size override — so
 *  the reconnect-path resize lands on the same dims the canvas will compute and
 *  the backend no-ops it instead of firing a spurious SIGWINCH (each SIGWINCH
 *  makes Ink TUIs clear+reprint their full frame into scrollback). */
function calcGridSize(container: HTMLElement, terminalId: string): { rows: number; cols: number } {
	const fontSize = terminalsStore.state.terminals[terminalId]?.fontSize ?? settingsStore.state.defaultFontSize;
	const fontFamily = settingsStore.getFontFamily();
	const fontWeight = settingsStore.state.fontWeight;
	const dpr = window.devicePixelRatio || 1;
	const m = getSharedMetrics(fontSize, fontFamily, dpr, snapLineHeight(fontSize), fontWeight);
	const box = gridBox(container);
	const d = gridDimsForBox(box.width, box.height, m.cellWidth, m.cellHeight);
	return { rows: Math.max(2, d.rows), cols: Math.max(2, d.cols) };
}

export const Terminal: Component<TerminalProps> = (props) => {
	let containerRef: HTMLDivElement | undefined;
	let sessionId: string | null = null;
	const [_currentSessionId, setCurrentSessionId] = createSignal<string | null>(null);
	// Without a session there is nothing to read, so the grid (and its exit notice) stays on screen.
	const chatActive = () => terminalsStore.get(props.id)?.viewMode === "chat" && _currentSessionId() !== null;
	const [spawnError, setSpawnError] = createSignal<string | null>(null);

	const [canvasTerminalRef, setCanvasTerminalRef] = createSignal<CanvasTerminalRef | undefined>();
	let pendingCanvasFocus = false;
	let chatSearchRef: TranscriptSearchRef | undefined;
	/** The transcript's own jump to the end, the same action as its "New text below" control. */
	let chatScrollToBottom: (() => void) | undefined;
	/** The Compose send path: queue while a Chat agent is busy, else send with agent Enter semantics. */
	const sendComposeText = async (text: string): Promise<void> => {
		if (chatActive()) chatScrollToBottom?.();
		if (
			chatActive() &&
			terminalsStore.get(props.id)?.shellState === "busy" &&
			terminalsStore.get(props.id)?.agentType &&
			!["question", "error"].includes(terminalsStore.get(props.id)?.sessionActivity ?? "")
		) {
			await submitCompose("enqueue", sessionId, async (id) => {
				const outcome = await pty.enqueueCommand(id, text);
				terminalsStore.update(props.id, { queuedCommands: outcome.queued });
				void chatViewStore.refreshQueue(id).catch(() => {});
			});
			return;
		}
		const rollback = sessionId ? chatViewStore.beginSubmission(sessionId, text) : () => {};
		try {
			await submitCompose("send", sessionId, (id) =>
				pty.sendCommand(id, text, terminalsStore.get(props.id)?.agentType),
			);
		} catch (error) {
			rollback();
			throw error;
		}
	};

	const {
		visible: searchVisible,
		focusToken: searchFocusToken,
		open: openSearchBar,
		close: closeSearchBar,
	} = createSearchVisibility();
	const [composeOpen, setComposeOpen] = createSignal(false);
	const [pendingComposeText, setPendingComposeText] = createSignal("");
	// Per tab, session-only: a pinned composer replaces the agent's own input box
	// for this terminal, so send and Esc leave it open.
	const [composePinned, setComposePinned] = createSignal(false);
	const [composeFocusRequest, setComposeFocusRequest] = createSignal(0);
	const [composeTextRequest, setComposeTextRequest] = createSignal(0);
	let insertComposeText: ((text: string) => boolean) | undefined;
	// Chat owns its input slot without changing this tab's CLI Compose preferences.
	const composeVisible = () => chatActive() || composeOpen();
	const composeDocked = () => chatActive() || composePinned();
	// The agent of a tab that an app restart removed returns here: so does its unsent text.
	createEffect(
		on(
			() => terminalsStore.get(props.id)?.tuicSession,
			(tuicSession) => {
				const draft = tuicSession && !pendingComposeText() ? takeDraft(tuicSession) : undefined;
				if (!draft) return;
				setPendingComposeText(draft.text);
				if (draft.open) setComposeOpen(true);
				setComposeTextRequest((n) => n + 1);
			},
		),
	);
	createEffect(
		on(chatActive, (active, wasActive) => {
			closeSearchBar();
			chatSearchRef?.close();
			if (active) setComposeFocusRequest((n) => n + 1);
			// One return path for the switch, native answers and unavailable Chat.
			else if (wasActive && isVisible() && terminalsStore.state.activeId === props.id) {
				const focused = document.activeElement;
				// An asynchronous fallback must not redirect another editor's typing to the PTY.
				if (focused?.matches("input, textarea, [contenteditable='true']") && !containerRef?.contains(focused)) return;
				canvasTerminalRef()?.focus();
			}
		}),
	);
	/** After a send, an unpinned composer is done; a pinned one keeps the caret. */
	const finishCompose = (remainingDraft: string) => {
		setPendingComposeText(remainingDraft);
		// A different Compose instance may already be showing the same draft.
		setComposeTextRequest((n) => n + 1);
		if (composeDocked()) return;
		setComposeOpen(false);
		canvasTerminalRef()?.focus();
	};
	const [reconnecting, setReconnecting] = createSignal<{ attempt: number; max: number } | null>(null);
	let sessionInitialized = false;
	let creatingSession = false;
	let disposed = false;
	let unsubscribePty: Unsubscribe | undefined;
	// Tauri's `listen()` resolves to `async () => _unlisten(...)`: calling these
	// returns a PROMISE that rejects when the listener is already gone. Typed as
	// such so every teardown goes through `safeUnlisten` instead of a
	// synchronous try/catch that cannot see the rejection.
	let unlistenParsed: (() => unknown) | undefined;
	let unlistenClipboardStore: (() => unknown) | undefined;

	/** Stop listening to the current session; the three teardowns (reconnect failure,
	 *  suspend, unmount) share it. */
	const detachSessionListeners = () => {
		safeUnlisten(unsubscribePty);
		unsubscribePty = undefined;
		safeUnlisten(unlistenParsed);
		unlistenParsed = undefined;
		safeUnlisten(unlistenClipboardStore);
		unlistenClipboardStore = undefined;
	};

	// Auto-retry after a server error is owned by the backend (api_retry.rs), so a
	// session without a mounted Terminal retries too. This component only shows the hint.
	const [retryHint, setRetryHint] = createSignal(false);
	createEffect(() => {
		if (terminalsStore.get(props.id)?.sessionActivity !== "error") setRetryHint(false);
	});
	let agentDetectTimer: ReturnType<typeof setTimeout> | undefined;
	let rafHandle = 0;
	/** Disposer for the bounded zero-size retry, so it cannot outlive the effect run. */
	let cancelSizeRetry: (() => void) | null = null;

	const mountedAt = performance.now();
	let lastDataAtTimestamp = 0;
	let planFileNotified = false;

	let prevAwaitingInput: AwaitingInputType = null;
	createEffect(() => {
		const current = terminalsStore.get(props.id)?.sessionActivity === "error" ? "error" : null;
		if (getAwaitingInputSound(prevAwaitingInput, current) === "error") notificationsStore.playError(props.id);
		prevAwaitingInput = current;
	});

	// Original tab name before any OSC title overwrote it
	let originalName: string | null = null;

	const pty = usePty();

	// Launch readiness can arrive before or after command preparation. State
	// snapshots also carry idle when the first prompt predates subscription.
	createEffect(() => {
		const terminal = terminalsStore.get(props.id);
		const targetSessionId = terminal?.sessionId;
		const command = terminal?.pendingInitCommand;
		if (disposed || !targetSessionId || !command || terminal.shellState !== "idle") return;
		untrack(() => {
			terminalsStore.update(props.id, { pendingInitCommand: null });
			pty
				.sendCommand(targetSessionId, command, null)
				.catch((error) => appLogger.error("terminal", "Failed to write init command", { error: String(error) }));
		});
	});

	/** Track PTY activity for the activity dashboard. CanvasTerminal handles
	 *  rendering and plugin dispatch; this callback only updates store metadata.
	 *
	 *  Driven by the backend's payload-free activity pulse, not by output bytes:
	 *  it never needed the data, and on desktop no output crosses IPC at all.
	 *  Deriving this from grid frames instead would not work — CanvasTerminal
	 *  stops acking frames while a terminal is hidden (the IntersectionObserver
	 *  flow control), which is exactly the background-tab case the unread flag
	 *  exists to report. */
	const handlePtyActivity = () => {
		if (disposed) return;
		const now = Date.now();
		// The producer already throttles to ~1/s; this guard keeps the store
		// write bounded regardless of what that window is set to.
		if (!lastDataAtTimestamp || now - lastDataAtTimestamp > 1000) {
			lastDataAtTimestamp = now;
			terminalsStore.touchLastDataAt(props.id, now);
		}
	};

	const handlePtyTitle = (title: string) => {
		if (disposed) return;
		const term = terminalsStore.get(props.id);
		if (
			!term ||
			!shouldApplyOscTitle({
				nameIsCustom: term.nameIsCustom,
				nameFromSpawn: term.nameFromSpawn,
				launchTitlePending: term.launchTitlePending,
				agentIntent: term.agentIntent,
				intentTabTitle: settingsStore.state.intentTabTitle,
			})
		)
			return;
		if (!title) {
			if (originalName) terminalsStore.update(props.id, { name: originalName });
		} else {
			const cleaned = cleanOscTitle(title);
			if (cleaned) {
				if (!originalName) originalName = terminalsStore.get(props.id)?.name || null;
				terminalsStore.update(props.id, { name: cleaned });
			} else if (originalName) {
				terminalsStore.update(props.id, { name: originalName });
			}
		}
	};

	// The flat view stays mounted while a split pane or floating view owns the tab.
	// Use hosting, not visibility: an inactive tab still needs its metadata events.
	const ownsSessionEvents = () => {
		if (props.alwaysVisible) return true;
		if (terminalsStore.isDetached(props.id)) return false;
		const inSplit = paneLayoutStore.isSplit() && !!paneLayoutStore.getGroupForTab(props.id);
		return !!props.paneHosted === inSplit;
	};

	/** Set up event listeners for a known session ID */
	const attachSessionListeners = async (targetSessionId: string) => {
		const acceptsEvents = () => !disposed && sessionId === targetSessionId && ownsSessionEvents();
		// Shared handler for structured events from Rust OutputParser.
		// Used by both Tauri (listen) and browser (WebSocket onParsed) modes.
		const handleParsedEvent = (parsed: ParsedEvent) => {
			if (!acceptsEvents()) return;
			switch (parsed.type) {
				case "progress": {
					// Ignore indeterminate progress: the tab already shows detected activity.
					// Keep the bar for measured progress and honor explicit removal.
					if (parsed.state === 0) {
						terminalsStore.update(props.id, { progress: null });
					} else if (parsed.state === 1 || parsed.state === 2 || parsed.state === 4) {
						terminalsStore.update(props.id, { progress: Math.min(100, Math.max(0, parsed.value)) });
					}
					break;
				}
				case "status-line": {
					terminalsStore.update(props.id, {
						currentTask: parsed.task_name,
					});
					break;
				}
				case "active-subtasks": {
					terminalsStore.update(props.id, { activeSubTasks: parsed.count });
					break;
				}
				case "rate-limit": {
					const terminal = terminalsStore.get(props.id);
					const detectedAgent = terminal?.agentType;
					appLogger.debug(
						"terminal",
						`[RateLimit] pattern=${parsed.pattern_name} matched="${parsed.matched_text}" agent=${detectedAgent ?? "none"} shellState=${terminal?.shellState} sessionId=${targetSessionId}`,
					);
					if (terminal?.shellState === "busy") {
						appLogger.debug(
							"terminal",
							`[RateLimit] IGNORED (shellState=busy, likely false positive) pattern=${parsed.pattern_name}`,
						);
						break;
					}
					const existing = rateLimitStore.getRateLimitInfo(targetSessionId);
					const recentlyDetected = existing && Date.now() - existing.detectedAt < 5000;
					if (detectedAgent && !recentlyDetected) {
						const info = {
							agentType: detectedAgent,
							sessionId: targetSessionId,
							retryAfterMs: parsed.retry_after_ms,
							message: `Rate limit detected (${parsed.pattern_name}): ${parsed.matched_text}`,
							detectedAt: Date.now(),
						};
						rateLimitStore.addRateLimit(info);
						appLogger.info(
							"terminal",
							`[Notify] ${props.id} warning — rate-limit pattern=${parsed.pattern_name} matched="${parsed.matched_text}"`,
						);
						notificationsStore.play("warning", { originSessionId: props.id });
					}
					break;
				}
				case "question": {
					// One-shot effects/plugins consume parsed events; the backend
					// SessionState snapshot is the only durable awaiting authority.
					break;
				}
				case "question-cleared": {
					// Snapshot reconciliation clears the durable badge.
					break;
				}
				case "usage-limit": {
					const current = terminalsStore.get(props.id)?.usageLimit;
					if (current?.percentage !== parsed.percentage || current?.limitType !== parsed.limit_type) {
						terminalsStore.update(props.id, {
							usageLimit: { percentage: parsed.percentage, limitType: parsed.limit_type },
						});
					}
					break;
				}
				case "usage-exhausted": {
					setRetryHint(false);
					appLogger.warn("terminal", `[UsageExhausted] ${props.id} reset_time=${parsed.reset_time ?? "unknown"}`);
					break;
				}
				case "plan-file":
					if (terminalsStore.state.activeId !== props.id && !planFileNotified) {
						planFileNotified = true;
						appLogger.info("terminal", `[Notify] ${props.id} info — plan-file path="${parsed.path}" (background tab)`);
						notificationsStore.play("info", { originSessionId: props.id });
					}
					break;
				case "user-input":
					planFileNotified = false;
					// Record the prompt row for the green scrollbar marker. line < 0 (the
					// keystroke-reconstructed path) is ignored by the store.
					terminalsStore.addUserPromptLine(props.id, parsed.line);
					// A submitted prompt starts a new turn. Clear old choices and allow
					// new ones even when busy was emitted before this input echo.
					terminalsStore.update(props.id, { suggestDismissed: false, suggestedActions: null, activeSubTasks: 0 });
					// The next backend snapshot owns question retraction.
					break;
				case "api-error": {
					const agent = terminalsStore.get(props.id)?.agentType;
					const { error_kind: kind, pattern_name: patternName, matched_text: matchedText } = parsed;
					appLogger.debug(
						"terminal",
						`[ApiError] ${props.id} pattern=${patternName} kind=${kind} agent=${agent ?? "none"} matched="${matchedText}"`,
					);
					const label = agent ?? "Agent";
					const kindLabel = kind === "server" ? "server error" : kind === "auth" ? "auth failure" : "API error";
					appLogger.error("terminal", `${label}: ${kindLabel} (${patternName})`);

					// The backend snapshot owns failure visibility and recovery.
					setRetryHint(kind === "server");
					break;
				}
				case "tool-error":
					// The backend snapshot owns the error state (last_error).
					setRetryHint(false);
					break;
				case "agent-session-conflict": {
					const oldUuid = terminalsStore.get(props.id)?.tuicSession;
					const newUuid = randomUuid();
					terminalsStore.update(props.id, { tuicSession: newUuid });
					appLogger.warn(
						"terminal",
						`[AgentSessionConflict] ${props.id} kind=${parsed.kind} — tuicSession regenerated ${oldUuid} → ${newUuid}`,
					);
					break;
				}
				case "intent": {
					const term = terminalsStore.get(props.id);
					const agentType = term?.agentType;
					const perAgentEnabled = agentType
						? (agentConfigsForRepo(props.cwd).getIntentTabTitle(agentType) ?? true)
						: true;
					handleIntentEvent({
						terminalId: props.id,
						text: parsed.text,
						title: parsed.title,
						globalEnabled: settingsStore.state.intentTabTitle,
						perAgentEnabled,
					});
					// Intent/suggest row overlays handled by installRenderObserver
					break;
				}
				case "suggest":
					// The backend publishes choices once the agent is ready, even
					// while background descendants keep the shell busy. Completion
					// remains separately gated; show this turn's choices directly.
					if (settingsStore.state.suggestFollowups && parsed.items?.length) {
						const t = terminalsStore.get(props.id);
						if (t && !t.suggestDismissed) {
							terminalsStore.setSuggestedActions(props.id, parsed.items);
						} else if (t?.suggestDismissed) {
							appLogger.debug("terminal", `[Suggest] ${props.id} → dropped (dismissed)`);
						}
					}
					break;
				case "shell-state": {
					// This is the raw shell atom. An agent terminal takes its shellState
					// only from the normalized `session-state-changed` snapshot, which
					// this same event republishes (#3159-eee1); a plain terminal has no
					// snapshot normalization, so the atom is its state.
					const rawShell = terminalsStore.get(props.id)?.agentType ? {} : { shellState: parsed.state };
					if (parsed.state !== "idle") {
						// Shell goes busy: clear stale suggest from previous cycle and reset
						// `suggestDismissed` so the next turn's suggestions (delivered by
						// the backend once shell returns to idle) can show.
						terminalsStore.update(props.id, {
							...rawShell,
							suggestedActions: null,
							suggestDismissed: false,
						});
					}
					if (parsed.state === "idle") {
						// Idle arrives first; any parked `suggest:` items follow on a later
						// silence-timer tick (backend-gated). No promotion logic needed here.
						terminalsStore.update(props.id, rawShell);
						// Idle: detect agent immediately — only idle can clear a detected agent
						detectAgentForTerminal(props.id, "idle").catch((err) =>
							appLogger.warn("terminal", "[AgentDetect] unexpected error", { error: String(err), termId: props.id }),
						);
					} else {
						// Busy: detect agent after 500ms debounce (can discover, never clear)
						clearTimeout(agentDetectTimer);
						agentDetectTimer = setTimeout(() => {
							detectAgentForTerminal(props.id, "busy").catch((err) =>
								appLogger.warn("terminal", "[AgentDetect] unexpected error", { error: String(err), termId: props.id }),
							);
						}, 500);
					}
					break;
				}
				case "slash-menu":
					// Desktop renders the TUI natively — no overlay needed. Plugins
					// still receive the event via dispatchStructuredEvent below.
					break;
				case "choice-prompt": {
					const isActive = terminalsStore.state.activeId === props.id;
					appLogger.info(
						"terminal",
						`[ChoicePrompt] ${props.id} title="${parsed.title}" options=${parsed.options.length}${isActive ? "" : " (background)"}`,
					);
					if (!isActive) {
						notificationsStore.play("warning", { originSessionId: props.id });
					}
					break;
				}
				case "choice-cleared":
					// Durable choice state comes from the backend snapshot; plugins
					// still receive this one-shot lifecycle event below.
					break;
				case "agent-block": {
					if (parsed.action === "start") {
						terminalsStore.handleOsc133(props.id, "A", parsed.line);
					} else if (parsed.action === "end") {
						terminalsStore.handleOsc133(props.id, "D", parsed.line, parsed.exit_code ?? undefined);
					}
					break;
				}
			}

			pluginRegistry.dispatchStructuredEvent(parsed.type, parsed, targetSessionId);
		};

		// PTY activity + exit via transport abstraction (Tauri listen or WebSocket).
		// The output bytes are ignored: browser mode still streams them over this
		// socket for other consumers, desktop sends none, and neither is what this
		// component needs — see handlePtyActivity.
		const unsubscribeNew = await subscribePty(
			targetSessionId,
			() => {},
			() => {
				if (disposed || sessionId !== targetSessionId) return;
				// Suspend closes the PTY on purpose and keeps the tab as it is.
				if (isSuspendingOrSuspended(props.id)) return;
				// Even a hidden sibling must drop its canvas binding before it can become visible again.
				if (!ownsSessionEvents()) {
					sessionId = null;
					setCurrentSessionId(null);
					return;
				}
				// Guard: terminal may have been removed from the store already
				// (e.g. pane closed). Updating a removed entry would recreate it as a ghost.
				const stillExists = terminalsStore.get(props.id);
				const hadAgent = stillExists?.agentType != null;
				if (stillExists) {
					// Restore original tab name if it was overwritten by OSC title
					if (originalName && !stillExists.nameIsCustom) {
						terminalsStore.update(props.id, { name: originalName });
					}
					if (hadAgent) {
						// Agent finished: keep the tab with a grey "exited" dot so the user
						// can read the final output and re-launch. Without this a dead session
						// keeps its last shellState forever — a ghost tab that looks idle.
						//
						// DEFERRED (2026-09-02) — this does not actually deliver either half of
						// that promise. `sessionId: null` collapses the <Show> around
						// CanvasTerminal, so the final output is erased at the moment of exit;
						// `agentType: null` then discards what would have to be re-launched. The
						// content area now says so (see the exited fallback below) instead of
						// going black, which was the visible bug. Keeping the output needs
						// CanvasTerminal mounted against a dead sid — its ~35 async IPC handlers
						// would keep polling a session the backend reaps after TOMBSTONE_TTL_MS
						// (5 min), so it is a real design change, not a tweak. Needs Boss.
						terminalsStore.update(props.id, {
							shellState: "exited",
							sessionId: null,
							currentTask: null,
							currentTool: null,
							agentType: null,
							agentSessionId: null,
						});
						terminalsStore.clearAwaitingInput(props.id);
						pluginRegistry.notifyStateChange({
							type: "agent-stopped",
							sessionId: targetSessionId,
							terminalId: props.id,
						});
					} else {
						// Plain interactive shell exited: drop the session refs and let the
						// app close the tab (see notifyShellExit below) — a dead shell must
						// not linger as a grey ghost dot.
						terminalsStore.update(props.id, { sessionId: null });
						terminalsStore.clearAwaitingInput(props.id);
					}
				}
				sessionId = null;
				setCurrentSessionId(null);
				props.onSessionExit?.(props.id);
				// Plain shell exit: close the tab via the app-level onShellExit handler.
				// This is the single owner of local session-exit handling; the global
				// session-closed listener deliberately stays remote-only.
				if (stillExists && !hadAgent) {
					terminalsStore.notifyShellExit(props.id);
				}
			},
			{
				onActivity: () => {
					if (acceptsEvents()) handlePtyActivity();
				},
				onTitle: (title) => {
					if (acceptsEvents()) handlePtyTitle(title);
				},
				onReconnecting: (attempt, max) => setReconnecting({ attempt, max }),
				onReconnected: () => setReconnecting(null),
				// Browser mode: receive parsed events via WebSocket JSON frames
				onParsed: (frame) => {
					if (frame.type === "parsed" && frame.event) {
						handleParsedEvent(frame.event as ParsedEvent);
					}
				},
				onStateChange: (snapshot) => {
					if (!acceptsEvents()) return;
					applySessionStateEvent({ session_id: targetSessionId, state: snapshot });
				},
			},
		);
		// The terminal was closed, or took another session, while the subscription was being
		// set up: nothing else owns this handle (cleanup already ran), so release it here.
		if (disposed || sessionId !== targetSessionId) {
			safeUnlisten(unsubscribeNew);
			return;
		}
		unsubscribePty = unsubscribeNew;

		// Tauri-only listeners (clipboard store, shell state sync)
		if (isTauri() && !getSessionConnection(targetSessionId)) {
			const { listen } = await import("@tauri-apps/api/event");
			unlistenParsed = await listen<ParsedEvent>(`pty-parsed-${targetSessionId}`, (event) => {
				handleParsedEvent(event.payload);
			});
			if (disposed) {
				safeUnlisten(unlistenParsed);
				unlistenParsed = undefined;
				return;
			}

			// No `pty-osc133` listener here: CanvasTerminal subscribes to the same
			// event through the transport, and is the only subscriber.
			// A second desktop delivery would reach a sink that is not idempotent
			// for the `A` marker — `handleOsc133` finalizes the block the first
			// delivery had just installed, inventing one empty command block per
			// prompt. `agent-block` above still feeds the same sink, but that is a
			// different source for agents with no shell integration, not a copy.

			// Listen for OSC 52 clipboard store from Rust (native renderer).
			// OSC 52 is honored from anywhere in the byte stream, so a displayed file/log
			// can overwrite the clipboard. Surface a non-blocking notice on every write and
			// let the user disable OSC 52 entirely via settings. (Gated here, off the
			// per-byte parse hot path — this fires once per actual OSC 52 sequence.)
			unlistenClipboardStore = await listen<string>(`pty-clipboard-store-${targetSessionId}`, (event) => {
				if (!acceptsEvents() || !settingsStore.state.osc52Clipboard) return;
				writeClipboard(event.payload).catch(() => {});
				const name = terminalsStore.get(props.id)?.name || "terminal";
				toastsStore.add("Clipboard updated", `by ${name}`, "info");
			});
			if (disposed) {
				safeUnlisten(unlistenClipboardStore);
				unlistenClipboardStore = undefined;
				return;
			}

			// Sync shell state from Rust — covers events missed while unsubscribed
			// (e.g. tab switch, branch switch, component remount).
			// The raw atom, so plain terminals only: an agent terminal already holds
			// the normalized snapshot, which the atom must not override (#3159-eee1).
			invoke<string | null>("get_shell_state", { sessionId: targetSessionId })
				.then((rustState) => {
					if (acceptsEvents() && rustState && !terminalsStore.get(props.id)?.agentType) {
						const current = terminalsStore.get(props.id)?.shellState;
						if (current !== rustState) {
							appLogger.debug("terminal", `[ShellState] ${props.id} sync from Rust: "${current}" → "${rustState}"`);
							if (isShellState(rustState)) {
								terminalsStore.update(props.id, { shellState: rustState });
							}
						}
					}
				})
				.catch((err) => {
					appLogger.debug("terminal", "Shell state sync failed", { sessionId, error: String(err) });
				});
		}
	};

	// Eagerly attach listeners for existing sessions (before terminal.open())
	// This prevents data loss when PTY output arrives while terminal is on a background tab
	let sessionListenersReady: Promise<boolean> = Promise.resolve(false);
	const existingSessionId = terminalsStore.get(props.id)?.sessionId;
	if (existingSessionId) {
		sessionId = existingSessionId;
		setCurrentSessionId(existingSessionId);
		// attachSessionListeners syncs shell state from Rust via get_shell_state
		sessionListenersReady = attachSessionListeners(existingSessionId).then(
			() => true,
			(err) => {
				appLogger.error("terminal", "Failed to attach session listeners", err);
				return false;
			},
		);
	}

	/** Initialize PTY session and event listeners */
	const initSession = async () => {
		if (sessionInitialized || !containerRef) return;
		// A suspended tab has no PTY on purpose; resuming clears the flag and re-runs this.
		if (terminalsStore.get(props.id)?.suspended) return;
		sessionInitialized = true;
		// A hidden flat view can mount before its split-pane sibling creates the
		// PTY. Adopt the live binding when this view first becomes visible.
		const liveSessionId = terminalsStore.get(props.id)?.sessionId;
		if (liveSessionId && liveSessionId !== sessionId) {
			detachSessionListeners();
			sessionId = liveSessionId;
			setCurrentSessionId(liveSessionId);
			sessionListenersReady = Promise.resolve(false);
		}
		if (isPerfDebug()) {
			const spawnMs = Math.round(performance.now() - mountedAt);
			appLogger.info(
				"terminal",
				`initSession(${props.id}) — existing sessionId=${sessionId ?? "null"} spawnDelay=${spawnMs}ms`,
			);
		}

		const grid = calcGridSize(containerRef, props.id);

		try {
			if (sessionId) {
				const reconnectingId = sessionId;
				try {
					if (isPerfDebug()) {
						const box = gridBox(containerRef);
						appLogger.diag.info("terminal", `resize_pty request reconnect ${grid.rows}x${grid.cols}`, {
							sessionId,
							caller: "reconnect",
							viewer: isTauri() ? "desktop" : "browser",
							rows: grid.rows,
							cols: grid.cols,
							boxWidth: box.width,
							boxHeight: box.height,
						});
					}
					await pty.resize(sessionId, grid.rows, grid.cols);
					if (sessionId !== reconnectingId) return;
				} catch (error) {
					if (disposed) return;
					appLogger.warn("terminal", `Could not resize existing PTY ${reconnectingId}`, error);
					// A failed resize does not mean the child exited. Only an authoritative
					// local inventory can justify replacing the binding; mirrored rows can lag.
					if (!getSessionConnection(reconnectingId)) {
						const active = await pty.listActiveSessions().catch(() => undefined);
						if (disposed || terminalsStore.get(props.id)?.sessionId !== reconnectingId) return;
						if (active && !active.some((row) => row.session_id === reconnectingId)) {
							sessionId = null;
							setCurrentSessionId(null);
							detachSessionListeners();
						}
					}
				}
				if (disposed) return;
				if (sessionId) {
					// A failed listener handshake must not replace the live shell either.
					if (!(await sessionListenersReady)) {
						if (disposed || sessionId !== reconnectingId) return;
						detachSessionListeners();
						await attachSessionListeners(reconnectingId).catch((error) => {
							detachSessionListeners();
							appLogger.error("terminal", "Failed to reattach session listeners", error);
						});
					}
					if (!disposed && sessionId === reconnectingId) detectAgentForTerminal(props.id, "idle").catch(() => {});
					return;
				}
			}
			if (!sessionId) {
				const termData = terminalsStore.get(props.id);
				// The env flags describe the agent binary on the machine that will run
				// it. Local resolves without a round trip — it is loaded at boot.
				creatingSession = true;
				const machineConfigs = await ensureAgentConfigsForRepo(props.cwd);
				sessionId = await pty.createSession({
					rows: grid.rows,
					cols: grid.cols,
					shell: settingsStore.state.shell ?? null,
					cwd: props.cwd || null,
					tuic_session: termData?.tuicSession ?? null,
					restored: termData?.restoredIdentity ?? false,
					alias: termData?.alias ?? null,
					env: machineConfigs.getEnvFlags("claude"),
					agent_type: termData?.pendingInitCommand ? (termData.agentType ?? null) : null,
				});
				// The component can unmount during the await above (tab churn while
				// an agent like grok rapidly toggles visibility). setCurrentSessionId
				// then recomputes the now-disposed <Show when={_currentSessionId()}>
				// and throws "stale value from <Show>" — unhandled, it kills the
				// SolidJS root and the whole UI freezes while the backend stays alive.
				// Persist the new id (plain store write) so a remount reconnects
				// instead of leaking a duplicate PTY, then bail before any reactive write.
				if (disposed) {
					if (sessionId && terminalsStore.get(props.id)) {
						terminalsStore.setSessionId(props.id, sessionId);
					}
					return;
				}
				// CanvasTerminal chooses its transport at mount. Register ownership before
				// mounting it, or a fresh remote PTY is attached to local Tauri IPC.
				terminalsStore.setSessionId(props.id, sessionId);
				setCurrentSessionId(sessionId);
				if (sessionId) {
					if (!isTauri()) {
						browserCreatedSessions.add(sessionId);
					}
					await attachSessionListeners(sessionId);
					if (disposed) {
						terminalsStore.setSessionId(props.id, sessionId);
						return;
					}
				}
			}

			if (sessionId) {
				terminalsStore.setSessionId(props.id, sessionId);
			}
		} catch (err) {
			appLogger.error("terminal", `Failed to create PTY: ${err}`);
			if (!disposed)
				setSpawnError(err instanceof HttpRpcError ? err.detail : err instanceof Error ? err.message : String(err));
		} finally {
			creatingSession = false;
		}
	};

	// Check if this terminal is visible. A terminal in a pane-tree group is only
	// visible when it's the active tab of its group — otherwise every tab in the
	// group runs xterm/ResizeObserver/ScrollTracker/PTY-subscribe concurrently,
	// which multiplies background work by the number of tabs per pane.
	const isActiveInPaneGroup = () => {
		if (!paneLayoutStore.isSplit()) return false;
		const groupId = paneLayoutStore.getGroupForTab(props.id);
		if (!groupId) return false;
		return paneLayoutStore.state.groups[groupId]?.activeTabId === props.id;
	};
	const isVisible = () =>
		isTerminalVisible({
			alwaysVisible: !!props.alwaysVisible,
			paneHosted: !!props.paneHosted,
			active: terminalsStore.state.activeId === props.id,
			detached: terminalsStore.isDetached(props.id),
			inPaneGroup: paneLayoutStore.isSplit() && !!paneLayoutStore.getGroupForTab(props.id),
			activeInPaneGroup: isActiveInPaneGroup(),
		});

	// When this terminal becomes visible: init PTY session and auto-focus.
	// CanvasTerminal handles its own rendering lifecycle.
	//
	// `on(isVisible, …)` so the body runs ONLY on a visibility transition. A bare
	// createEffect re-ran on every tracked-store write and each re-run scheduled
	// another `canvasTerminalRef().focus()`, which yanked the caret out of the
	// search bar (and the compose panel) while the user was still typing in it.
	createEffect(
		on(isVisible, (visible) => {
			if (!visible) return;
			if (terminalsStore.get(props.id)?.suspended) {
				void resumeTerminal(props.id);
				return;
			}
			const containerIsSized = () => !!containerRef && containerRef.offsetWidth > 0 && containerRef.offsetHeight > 0;

			rafHandle = requestAnimationFrame(() => {
				rafHandle = 0;
				if (!containerIsSized()) {
					// Container not ready — retry on the next frames, but bounded and
					// cancellable: a pane the user leaves collapsed never gets a size.
					cancelSizeRetry = retryUntilSized(
						containerIsSized,
						() =>
							initSession().catch((e) =>
								appLogger.error("terminal", "initSession failed after size retry", { error: String(e) }),
							),
						() =>
							appLogger.warn(
								"terminal",
								`Container stayed zero-size for ${SIZE_RETRY_MAX_FRAMES} frames — giving up on init for ${props.id}`,
							),
					);
					return;
				}
				initSession().catch((e) => appLogger.error("terminal", "initSession failed", { error: String(e) }));

				// Never steal the caret from a field the user is typing in — the search
				// bar and the compose panel live inside this same terminal wrapper.
				if (terminalsStore.state.activeId === props.id && !focusIsInsideOwnInput(document.activeElement, props.id)) {
					if (chatActive()) setComposeFocusRequest((n) => n + 1);
					else canvasTerminalRef()?.focus();
				}
			});

			onCleanup(() => {
				if (rafHandle) cancelAnimationFrame(rafHandle);
				rafHandle = 0;
				cancelSizeRetry?.();
				cancelSizeRetry = null;
			});
		}),
	);

	const releaseSession = () => {
		if (sessionId) pluginRegistry.removeSession(sessionId);
		detachSessionListeners();
		sessionId = null;
		setCurrentSessionId(null);
		sessionInitialized = false;
	};
	/** Attach the session the store holds for this tab, opened by someone else. */
	const attachStoredSession = () => {
		sessionId = terminalsStore.get(props.id)?.sessionId ?? null;
		setCurrentSessionId(sessionId);
		if (sessionId)
			sessionListenersReady = attachSessionListeners(sessionId).then(
				() => true,
				(err) => {
					appLogger.error("terminal", "Failed to attach resumed session listeners", err);
					return false;
				},
			);
		if (isVisible())
			initSession().catch((e) => appLogger.error("terminal", "initSession failed after resume", { error: String(e) }));
	};

	// Suspend detaches the PTY; resume attaches the replacement already opened by Rust.
	createEffect(
		on(
			() => terminalsStore.get(props.id)?.suspended ?? false,
			(suspended) => {
				if (suspended) releaseSession();
				else attachStoredSession();
			},
			{ defer: true },
		),
	);

	// The app restarted behind an open page and the same agent runs in a new PTY: the store
	// binds this tab to it. Staying on the old session would show its grid, send input to it,
	// and let its late exit end the new one.
	createEffect(
		on(
			() => terminalsStore.get(props.id)?.sessionId ?? null,
			(stored) => {
				if (!stored || stored === sessionId || creatingSession) return;
				if (terminalsStore.get(props.id)?.suspended) return;
				// A view that never had a session adopts the live one when it becomes visible.
				if (!sessionId && !sessionInitialized) return;
				releaseSession();
				setReconnecting(null);
				attachStoredSession();
			},
			{ defer: true },
		),
	);

	// Alt-screen recovery: when an agent exits without leaving alt-screen,
	// inject exit sequences directly into the terminal grid (display side only).
	// Never writes to PTY stdin — that would leak as shell input.
	let lastAgentType: string | null = null;
	createEffect(() => {
		const curr = terminalsStore.get(props.id)?.agentType ?? null;
		if (lastAgentType !== null && curr === null && sessionId) {
			invoke<boolean>("terminal_exit_alt_screen", { sessionId })
				.then((wasAlt) => {
					if (wasAlt) {
						appLogger.debug(
							"terminal",
							`[Recovery] ${props.id} exited alt-screen after agent "${lastAgentType}" → null`,
						);
					}
				})
				.catch(() => {});
		}
		lastAgentType = curr;
	});

	onCleanup(() => {
		disposed = true;
		clearTimeout(agentDetectTimer);
		detachSessionListeners();

		if (sessionId) pluginRegistry.removeSession(sessionId);
	});

	const refMethods = {
		fit: () => canvasTerminalRef()?.refresh(),
		write: (data: string) => {
			if (sessionId)
				pty.write(sessionId, data).catch((err) => appLogger.error("terminal", "Failed to write to PTY", err));
		},
		writeln: (data: string) => {
			// PTY injection rule: writeln submits a line, so route through
			// sendCommand (agent-aware Enter; Ink raw-mode ignores a bare \n and
			// Windows needs \r\n). `write`/`input` below stay raw on purpose — they
			// are low-level byte escapes for plugins.
			if (sessionId)
				pty
					.sendCommand(sessionId, data, terminalsStore.get(props.id)?.agentType ?? null)
					.catch((err) => appLogger.error("terminal", "writeln failed", err));
		},
		input: (data: string) => {
			if (sessionId) pty.write(sessionId, data).catch((err) => appLogger.error("terminal", "input failed", err));
		},
		clear: () => {
			if (sessionId)
				pty.write(sessionId, "\x1b[2J\x1b[H\x1b[3J").catch((err) => appLogger.error("terminal", "clear failed", err));
		},
		refresh: () => canvasTerminalRef()?.refresh(),
		focus: () => {
			if (chatActive()) {
				setComposeFocusRequest((n) => n + 1);
				return;
			}
			const ref = canvasTerminalRef();
			if (ref) ref.focus();
			else pendingCanvasFocus = true;
		},
		getSessionId: () => sessionId,
		openSearch: () => {
			if (chatActive()) chatSearchRef?.open();
			else openSearchBar();
		},
		closeSearch: () => {
			closeSearchBar();
			chatSearchRef?.close();
		},
		toggleCompose: () => {
			if (chatActive()) {
				setComposeFocusRequest((n) => n + 1);
				return;
			}
			if (composePinned()) {
				// Pinned stays open: the shortcut moves the caret between the two inputs.
				if (focusIsInsideOwnInput(document.activeElement, props.id)) canvasTerminalRef()?.focus();
				else setComposeFocusRequest((n) => n + 1);
				return;
			}
			if (composeOpen()) {
				setComposeOpen(false);
				canvasTerminalRef()?.focus();
				return;
			}
			if (sessionId && !pendingComposeText()) {
				invoke("terminal_get_cursor_line", { sessionId })
					.then((raw) => {
						setPendingComposeText(stripPrompt(raw as string));
						setComposeOpen(true);
					})
					.catch(() => setComposeOpen(true));
			} else {
				setComposeOpen(true);
			}
		},
		sendComposeText,
		composeDraft: () => ({ text: pendingComposeText(), open: composeOpen() }),
		openComposeWithText: (text: string) => {
			setPendingComposeText(text);
			if (!chatActive()) setComposeOpen(true);
			setComposeTextRequest((n) => n + 1);
		},
		quoteIntoCompose: (text: string) => {
			if (insertComposeText?.(text)) return;
			setPendingComposeText(pendingComposeText() ? `${pendingComposeText().replace(/\s+$/, "")}\n\n${text}` : text);
			setComposeOpen(true);
			setComposeTextRequest((n) => n + 1);
		},
		searchBuffer: (query: string) => {
			if (!sessionId) return [];
			type RustMatch = { line_index: number; line_text: string; match_start: number; match_end: number };
			return invoke("terminal_search_buffer", { sessionId, query }).then((raw) => {
				const name = terminalsStore.get(props.id)?.name ?? props.id;
				return (raw as RustMatch[]).map((m) => ({
					terminalId: props.id,
					terminalName: name,
					lineIndex: m.line_index,
					lineText: m.line_text,
					matchStart: m.match_start,
					matchEnd: m.match_end,
				}));
			});
		},
		scrollToLine: (lineIndex: number) => {
			if (sessionId) invoke("terminal_scroll_to", { sessionId, line: lineIndex }).catch(() => {});
		},
		scrollToTop: () => {
			const sid = sessionId;
			if (sid) {
				queueTerminalScroll(sid, async () => {
					const [, total] = (await invoke("terminal_scroll_info", { sessionId: sid })) as [number, number, number];
					await invoke("terminal_scroll", { sessionId: sid, delta: total });
				}).catch(() => {});
			}
		},
		scrollToBottom: () => {
			// Chat hides the grid: scrolling it would move nothing the user can see.
			if (chatActive()) {
				chatScrollToBottom?.();
				return;
			}
			const sid = sessionId;
			if (sid) {
				queueTerminalScroll(sid, async () => {
					const [offset] = (await invoke("terminal_scroll_info", { sessionId: sid })) as [number, number, number];
					if (offset > 0) await invoke("terminal_scroll", { sessionId: sid, delta: -offset });
				}).catch(() => {});
			}
		},
		scrollPages: (pages: number) => {
			const sid = sessionId;
			if (sid) {
				queueTerminalScroll(sid, async () => {
					const [, , screenLines] = (await invoke("terminal_scroll_info", { sessionId: sid })) as [
						number,
						number,
						number,
					];
					const rows = screenLines || 24;
					await invoke("terminal_scroll", { sessionId: sid, delta: -(pages * rows) });
				}).catch(() => {});
			}
		},
		getSelection: () => canvasTerminalRef()?.getSelectionText() ?? "",
		getBufferLines: (startLine: number, endLine: number) => {
			if (!sessionId) return [];
			return invoke("terminal_get_lines", { sessionId, start: startLine, end: endLine }) as Promise<string[]>;
		},
		paste: (text: string) => canvasTerminalRef()?.paste(text),
	};

	onMount(() => {
		terminalsStore.update(props.id, { ref: refMethods });
	});

	// Re-register ref and resubscribe to grid channel after a REAL reattach: the
	// tab was detached into a floating window whose Terminal overwrote the grid
	// channel subscription and the ref in the store.
	//
	// Keyed on the detach, not on visibility alone. A plain tab switch also flips
	// visibility false→true, and resubscribing there wiped the grid on every
	// switch — `refresh()` drops the current frame before the replacement arrives,
	// so the user saw paint → wipe → paint.
	createEffect((prev: ReattachPhase) => {
		const { phase, resubscribe } = stepReattachPhase(prev, isVisible(), terminalsStore.isDetached(props.id));
		const shown = phase.visible && !prev.visible;
		// Another instance of this session (a split pane that has since closed, or
		// the copy in the flat list) took the single grid channel: this one gets no
		// frames until it resubscribes, while keystrokes still reach the PTY.
		const reclaim = shown && untrack(() => canvasTerminalRef()?.lostGrid() ?? false);
		// The store ref drives focus and paste. On show it must point at the copy
		// on screen, not at an unmounted pane instance.
		if (shown) terminalsStore.update(props.id, { ref: refMethods });
		if (resubscribe || reclaim) {
			requestAnimationFrame(() => {
				requestAnimationFrame(() => {
					const ref = canvasTerminalRef();
					if (!ref) return;
					ref
						.resubscribe()
						.then(() => ref.refresh())
						.catch((e) => appLogger.warn("terminal", "Grid resubscribe after reattach failed", { error: String(e) }));
				});
			});
		}
		return phase;
	}, REATTACH_PHASE_INITIAL);

	const handleBell = () => {
		const style = settingsStore.state.bellStyle;
		if (style === "none") return;
		if (style === "visual" || style === "both") {
			containerRef?.classList.add("bell-flash");
			setTimeout(() => containerRef?.classList.remove("bell-flash"), 150);
		}
		if (style === "sound" || style === "both") {
			notificationsStore.play("info", { originSessionId: props.id }).catch((err) => {
				appLogger.warn("terminal", "Bell audio playback failed", err);
			});
		}
	};

	const handleResume = () => {
		const cmd = sessionId && acceptResumeOffer(props.id);
		if (cmd && sessionId) {
			pty
				.sendCommand(sessionId, cmd, null)
				.catch((e) => appLogger.error("terminal", "Failed to write resume command", { error: String(e) }));
		}
	};

	/** What the tab was doing when it was saved — the intent if the agent declared one,
	 *  otherwise the last prompt. Both are restored from the session snapshot. */
	const resumeContext = () => {
		const term = terminalsStore.get(props.id);
		const intent = term?.agentIntent;
		if (intent) return `Intent: ${intent}`;
		const prompt = term?.lastPrompt;
		return prompt ? `Prompt: ${prompt}` : null;
	};

	const handleDismissResume = (e: MouseEvent) => {
		e.preventDefault();
		e.stopPropagation();
		dismissResumeOffer(props.id);
		canvasTerminalRef()?.focus();
	};

	/** True once this tab's backend session is gone for good: an agent finished
	 *  (pty-exit handler above) or a remote session closed. Deliberately keyed on
	 *  shellState, not on a null sessionId — that is also the pre-init state of a
	 *  freshly opened tab, which must not flash the notice before its PTY exists. */
	const sessionEnded = () => terminalsStore.get(props.id)?.shellState === "exited";

	const handleFileDragOver = (e: DragEvent) => {
		if (e.dataTransfer?.types?.includes("application/x-tuic-path")) {
			e.preventDefault();
			e.dataTransfer.dropEffect = "copy";
		}
	};

	const handleFileDrop = (e: DragEvent) => {
		const path = e.dataTransfer?.getData("application/x-tuic-path");
		if (!path || !sessionId) return;
		e.preventDefault();
		const quoted = `'${path.replaceAll("'", "'\\''")}' `;
		pty.write(sessionId, quoted);
		canvasTerminalRef()?.focus();
	};

	// The switch floats over the top-right corner of both views and is a sibling of each, so a wheel
	// landing on it reaches neither scroller: the scroll stalls while the pointer crosses it.
	const handleToggleWheel = (e: WheelEvent) => {
		e.preventDefault();
		if (!chatActive()) {
			canvasTerminalRef()?.wheel(e);
			return;
		}
		const transcript = (e.currentTarget as HTMLElement)
			.closest("[data-terminal-id]")
			?.querySelector("[data-terminal-chat]");
		transcript?.scrollBy({ top: e.deltaY, left: e.deltaX });
	};

	// Keep transcript focus for selection, copy and scrolling. Only actual typing
	// on its container returns to Compose; links, buttons and Find own their keys.
	const handleChatTyping = (event: KeyboardEvent) => {
		if (
			!chatActive() ||
			event.defaultPrevented ||
			event.isComposing ||
			event.metaKey ||
			event.ctrlKey ||
			event.altKey ||
			event.key.length !== 1 ||
			!(event.target instanceof HTMLElement) ||
			!event.target.hasAttribute("data-terminal-chat") ||
			!window.getSelection()?.isCollapsed
		)
			return;
		if (!insertComposeText?.(event.key)) return;
		event.preventDefault();
		event.stopPropagation();
	};

	// In Chat, PageDown goes to the end of the conversation, from the transcript
	// and from Compose alike. Capture phase: the Compose editor would otherwise
	// take the key first and move its caret. A scrollable dialog keeps its key.
	const handleChatPageDown = (event: KeyboardEvent) => {
		if (
			!chatActive() ||
			event.key !== "PageDown" ||
			event.isComposing ||
			event.shiftKey ||
			event.metaKey ||
			event.ctrlKey ||
			event.altKey ||
			(event.target instanceof Element && event.target.closest("[role='dialog']"))
		)
			return;
		event.preventDefault();
		event.stopPropagation();
		refMethods.scrollToBottom();
	};
	const bindChatPageDown = (wrapper: HTMLDivElement) => {
		wrapper.addEventListener("keydown", handleChatPageDown, true);
		onCleanup(() => wrapper.removeEventListener("keydown", handleChatPageDown, true));
	};

	return (
		<div
			ref={bindChatPageDown}
			class={s.wrapper}
			data-terminal-id={props.id}
			data-focus-target="terminal"
			onKeyDown={handleChatTyping}
			onDragOver={handleFileDragOver}
			onDrop={handleFileDrop}
		>
			<LongRunTip
				eligible={
					!!terminalsStore.get(props.id)?.agentType &&
					terminalsStore.isBusy(props.id) &&
					!settingsStore.state.preventSleepWhenBusy
				}
				busyDuration={terminalsStore.getBusyDuration(props.id)}
			/>
			<ContextualTip
				id="autoRetry"
				when={
					retryHint() &&
					terminalsStore.get(props.id)?.sessionActivity === "error" &&
					!!terminalsStore.get(props.id)?.agentType &&
					!agentConfigsForRepo(props.cwd).isAutoRetryEnabled(terminalsStore.get(props.id)!.agentType!)
				}
			/>
			<ViewModeToggle onOpenSettings={props.onOpenSettings} terminalId={props.id} onWheel={handleToggleWheel} />
			<ChatViewFallbackBanner terminalId={props.id} />
			<Show
				when={
					settingsStore.state.showLastPrompt &&
					terminalsStore.get(props.id)?.agentType &&
					(terminalsStore.get(props.id)?.agentIntent ||
						terminalsStore.get(props.id)?.lastPrompt ||
						terminalsStore.get(props.id)?.ptyDescription)
				}
			>
				<LastPromptBar
					intent={() => terminalsStore.get(props.id)?.agentIntent ?? null}
					ptyDescription={() => terminalsStore.get(props.id)?.ptyDescription ?? null}
					prompt={() => terminalsStore.get(props.id)?.lastPrompt ?? null}
				/>
			</Show>
			<Show when={reconnecting()}>
				{(info) => (
					<div class={s.reconnectBanner}>
						Reconnecting ({info().attempt}/{info().max})...
					</div>
				)}
			</Show>
			<Show when={terminalsStore.get(props.id)?.pendingResumeCommand}>
				<div
					class={s.resumeBanner}
					role="button"
					tabIndex={0}
					onClick={handleResume}
					onKeyDown={onClickKeyDown(handleResume)}
				>
					<span>
						Agent session was active — {resumeOfferStartsNew(props.id) ? "click to start a new one" : "click to resume"}
					</span>
					<Show when={resumeContext()}>
						{(ctx) => (
							<span class={s.resumeContext} title={ctx()}>
								{ctx()}
							</span>
						)}
					</Show>
					<Button variant="ghost" class={s.resumeDismiss} onClick={handleDismissResume} title="Dismiss">
						&times;
					</Button>
				</div>
			</Show>
			{/* Chat mode HIDES the grid (display:none, the background-tab path) and never
			    unmounts it: a disposed CanvasTerminal under a queued frame event froze the UI. */}
			<div ref={containerRef} class={s.content} classList={{ [s.contentHidden]: chatActive() }}>
				{/* Anchor search below the Context/view-switch row, not over its controls. */}
				<TerminalSearch
					visible={searchVisible()}
					focusToken={searchFocusToken()}
					canvasRef={canvasTerminalRef()}
					onClose={() => {
						closeSearchBar();
						canvasTerminalRef()?.focus();
					}}
				/>
				{/* keyed: pass sessionId as a stable string value, NOT the Show's reactive
				    accessor. CanvasTerminal's onFrame (and ~35 other async IPC handlers) re-read
				    props.sessionId on every backend frame. With a non-keyed Show, props.sessionId
				    is the Show children-accessor sid(); when a PTY auto-closes, pty-exit sets
				    _currentSessionId(null) → this Show collapses → CanvasTerminal unmounts, but a
				    frame event already queued in the WebView loop fires onFrame post-dispose,
				    reading sid() on the disposed <Show> → "Stale read from <Show>" → kills the
				    SolidJS root (whole UI frozen, hover-only, backend alive). keyed makes sid a
				    plain string captured at mount, immune to stale reads. Transitions are always
				    null↔id so CanvasTerminal already remounts on session change — no behavior change. */}
				{/* fallback: an exited tab is kept on purpose (grey dot, readable name), but
				    unmounting CanvasTerminal leaves .content an empty flex column — a black
				    void indistinguishable from a broken terminal. Say what happened instead. */}
				<Show
					keyed
					when={_currentSessionId()}
					fallback={
						<Show
							when={spawnError()}
							fallback={
								<>
									<Show when={terminalsStore.get(props.id)?.suspended}>
										<div class={s.exitedNotice} data-testid="terminal-suspended-notice">
											<span class={s.exitedTitle}>{t("terminal.suspended.title", "Suspended")}</span>
											<span class={s.exitedHint}>
												{t(
													"terminal.suspended.hint",
													"The process was ended to free memory and CPU. Resume opens a new session in the same folder.",
												)}
											</span>
											<Show when={resumeContext()}>
												{(ctx) => (
													<span class={s.resumeContext} title={ctx()}>
														{ctx()}
													</span>
												)}
											</Show>
											<Button class={s.resumeButton} type="button" onClick={() => void resumeTerminal(props.id)}>
												{t("terminal.suspended.resume", "Resume")}
											</Button>
										</div>
									</Show>
									<Show when={sessionEnded()}>
										<div class={s.exitedNotice} data-testid="terminal-exited-notice">
											<span class={s.exitedTitle}>{t("terminal.exited.title", "Session ended")}</span>
											<span class={s.exitedHint}>
												{t(
													"terminal.exited.hint",
													"The process exited and its output was released. Close this tab to remove it.",
												)}
											</span>
										</div>
									</Show>
								</>
							}
						>
							<div class={s.exitedNotice} role="alert">
								<span class={s.exitedTitle}>{t("terminal.spawnFailed", "Terminal could not start")}</span>
								<span class={s.exitedHint}>{spawnError()}</span>
							</div>
						</Show>
					}
				>
					{(sid) => (
						<CanvasTerminal
							sessionId={sid}
							terminalId={props.id}
							ownsSessionEvents={ownsSessionEvents}
							onOpenFilePath={props.onOpenFilePath}
							onSearchOpen={() => openSearchBar()}
							onSearchClose={() => closeSearchBar()}
							searchVisible={searchVisible()}
							onResume={handleResume}
							onResumeDismiss={() => dismissResumeOffer(props.id)}
							hasPendingResume={!!terminalsStore.get(props.id)?.pendingResumeCommand}
							onFocus={() => props.onFocus?.(props.id)}
							onCwdChange={props.onCwdChange}
							onRef={(ref) => {
								setCanvasTerminalRef(ref);
								if (pendingCanvasFocus) {
									// A focus requested before the canvas existed is replayed here, so
									// it can land arbitrarily late — after the user opened the search
									// bar and started typing. Same guard as the visibility effect:
									// the request is dropped, not queued, since by now the user has
									// told us where the caret belongs (#ce43).
									pendingCanvasFocus = false;
									if (!focusIsInsideOwnInput(document.activeElement, props.id)) ref.focus();
								}
							}}
							onBell={handleBell}
						/>
					)}
				</Show>
			</div>
			<Show keyed when={chatActive() ? _currentSessionId() : null}>
				{(sid) => (
					<TerminalChatView
						terminalId={props.id}
						sessionId={sid}
						onSearchRef={(ref) => {
							chatSearchRef = ref;
						}}
						onRegisterScrollToBottom={(jump) => {
							chatScrollToBottom = jump;
						}}
					/>
				)}
			</Show>
			<Show when={!composeOpen() && !chatActive()}>
				<ComposeToggle
					shortcut={keyFor("toggle-compose-panel")}
					queuedCount={() => terminalsStore.get(props.id)?.queuedCommands ?? 0}
					onOpen={() => setComposeOpen(true)}
					onLoadQueue={() => (sessionId ? pty.listQueuedCommands(sessionId) : Promise.resolve([]))}
				/>
			</Show>
			<Show when={composeVisible()}>
				<Suspense>
					<ComposePanel
						sessionId={sessionId ?? props.id}
						isOpen={composeVisible}
						initialText={pendingComposeText}
						onTextChange={setPendingComposeText}
						onSubmitted={finishCompose}
						pinned={composeDocked}
						persistent={chatActive}
						reserveMinimum={() => !chatActive()}
						onTogglePin={() => setComposePinned(!composePinned())}
						onDismiss={() => {
							setComposePinned(false);
							setComposeOpen(false);
							canvasTerminalRef()?.focus();
						}}
						onInsertText={(insert) => {
							insertComposeText = insert;
						}}
						focusRequest={composeFocusRequest}
						textRequest={composeTextRequest}
						canEnqueue={() => !!terminalsStore.get(props.id)?.agentType}
						queuedCount={() => terminalsStore.get(props.id)?.queuedCommands ?? 0}
						onClearQueue={async () => {
							if (!sessionId) return;
							try {
								await pty.clearQueuedCommands(sessionId);
								terminalsStore.update(props.id, { queuedCommands: 0 });
							} catch (err) {
								appLogger.error("terminal", "ComposePanel clear queue failed", { sessionId, error: err });
								toastsStore.add("Could not clear queued commands", String(err), "error", true);
							}
						}}
						onLoadQueue={async () => {
							if (!sessionId) return [];
							try {
								return await pty.listQueuedCommands(sessionId);
							} catch (err) {
								appLogger.error("terminal", "ComposePanel list queue failed", { sessionId, error: err });
								toastsStore.add("Could not load queued commands", String(err), "error", true);
								return [];
							}
						}}
						onRecallQueued={async () => {
							const owner = sessionId;
							if (!owner) return null;
							try {
								const queue = await pty.listQueuedCommands(owner);
								const newest = queue.filter((item) => item.kind === "user_command").at(-1);
								if (!newest || sessionId !== owner) return null;
								if (!(await pty.removeQueuedCommand(owner, newest.id))) return null;
								terminalsStore.update(props.id, { queuedCommands: queue.length - 1 });
								return newest.text;
							} catch (err) {
								appLogger.error("terminal", "ComposePanel recall queued failed", { sessionId: owner, error: err });
								return null;
							}
						}}
						canSteerQueued={() => !["question", "error"].includes(terminalsStore.get(props.id)?.sessionActivity ?? "")}
						onSteerQueued={async (commandId) => {
							const owner = sessionId;
							if (!owner) return;
							try {
								await invoke("send_queued_agent_command_now", { sessionId: owner, commandId });
							} finally {
								const remaining = await pty.listQueuedCommands(owner);
								if (sessionId === owner) terminalsStore.update(props.id, { queuedCommands: remaining.length });
								void chatViewStore.refreshQueue(owner).catch(() => {});
							}
						}}
						onRemoveQueued={async (commandId) => {
							if (!sessionId) return;
							try {
								await pty.removeQueuedCommand(sessionId, commandId);
								// Same reason the enqueue path trusts its own count: the badge
								// and the list must react to the click, not to the 1s poll.
								const remaining = await pty.listQueuedCommands(sessionId);
								terminalsStore.update(props.id, { queuedCommands: remaining.length });
							} catch (err) {
								appLogger.error("terminal", "ComposePanel remove queued failed", { sessionId, error: err });
							}
						}}
						onEnqueue={async (text) => {
							await submitCompose("enqueue", sessionId, async (id) => {
								const outcome = await pty.enqueueCommand(id, text);
								// Trust the call's own count instead of waiting for the next 1s
								// lifecycle poll — the badge must react to the click.
								terminalsStore.update(props.id, { queuedCommands: outcome.queued });
							});
						}}
						onClose={() => {
							if (chatActive()) terminalsStore.setViewMode(props.id, "cli");
							else {
								if (!composePinned()) setComposeOpen(false);
								canvasTerminalRef()?.focus();
							}
						}}
						onSend={sendComposeText}
					/>
				</Suspense>
			</Show>
		</div>
	);
};

export default Terminal;
