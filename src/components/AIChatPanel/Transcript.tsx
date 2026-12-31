import type { MessageActionReaction, MessageActions } from "../../types/messageActions";
import { ChatResultFile } from "../shared/ChatResultFile";
import { projectChatResultFiles } from "../shared/chatResultFiles";
import { PromptContent } from "../shared/PromptContent";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import { isNoModelConfigured } from "./chatError";
import { EgoRenewOffer } from "./EgoRenewOffer";
/**
 * The conversation, drawn from the projection `acpTranscript` builds.
 *
 * Nothing here reaches for the store or the client: an entry arrives already
 * folded — chunks joined, tool-call updates merged into the card that opened
 * them, one plan rather than every intermediate copy of it — so this file is
 * only the shape each kind takes on screen.
 */

import {
	type Component,
	createEffect,
	createMemo,
	createSignal,
	For,
	type JSX,
	Match,
	onCleanup,
	onMount,
	Show,
	Switch,
} from "solid-js";
import type { SendNowMode } from "../../hooks/usePty";
import { t } from "../../i18n";
import type { AcpNoticeAction, AcpTranscriptEntry } from "../../stores/acpTranscript";
import { appLogger } from "../../stores/appLogger";
import { settingsStore } from "../../stores/settings";
import { transcriptPreferences } from "../../stores/transcriptPreferences";
import type { AcpSuggestedReplyReceipt, AcpTerminal, AcpToolCall, AcpToolCallContent } from "../../types/acp";
import { cx } from "../../utils";
import { writeClipboard } from "../../utils/clipboard";
import { handleOpenUrl } from "../../utils/openUrl";
import { projectChatProtocolText, REPLY_BULLET_BEFORE_ANSWER_RE } from "../../utils/replyMarkers";
import { hasChatAnswerMarker, stripChatAnswerMarkers } from "../../utils/stripAnswerMarkers";
import { TerminalUserText, terminalAnswerRows, terminalToolTitle, toolCommand } from "../Terminal/chatPresentation";
import { filePathRegex, matchWebUrls } from "../Terminal/linkProvider";
import { answerBlockRanges, type ChatBlock } from "../Terminal/suggestOverlay";
import { ContentRenderer } from "../ui/ContentRenderer";
import { Disclosure } from "../ui/Disclosure";
import s from "./AIChatPanel.module.css";
import { feedbackMessage, MessageMenu, quoteMessage } from "./MessageMenu";
import { ReplyChoices } from "./ReplyChoices";
import { diffChangePaths, ToolCallContent } from "./ToolCallContent";
import { ToolTitle } from "./ToolTitle";
import { TruncatedTextAction } from "./TruncatedTextAction";
import { WorkingIndicator } from "./WorkingIndicator";

/** Why a turn ended, for the turns that ended without an answer. */
const SETTLEMENTS: Record<string, string> = {
	empty: "Turn ended without a reply.",
	cancelled: "Turn cancelled.",
	refusal: "The agent refused this turn.",
	max_tokens: "The turn stopped: the answer ran out of room.",
	max_turn_requests: "The turn stopped: it reached its request limit.",
};

const NOTICE_LABELS: Record<AcpNoticeAction["kind"], { title: string; button: string }> = {
	open_result: { title: "Result ready", button: "Open result" },
	answer: { title: "Question", button: "Answer" },
	approve: { title: "Approval needed", button: "Approve" },
};

/** Every supported PTY steer stops the current request before delivery. */
const SEND_NOW_LABEL: Record<SendNowMode, string> = {
	interrupt: "Send now: stop the current request",
};

function settlement(stopReason: string): string {
	return SETTLEMENTS[stopReason] ?? `Turn ended: ${stopReason}.`;
}

const STATUS_CLASS: Record<string, string> = {
	pending: s.toolCallPending,
	in_progress: s.toolCallPending,
	paused: s.toolCallPaused,
	completed: s.toolCallSuccess,
	failed: s.toolCallFailure,
	cancelled: s.toolCallCancelled,
};

const STATUS_LABEL: Record<string, string> = {
	paused: "Paused",
	completed: "Completed",
	failed: "Failed",
	cancelled: "Cancelled",
};

/** A call that can still produce output; only such a call can be stopped. */
function isRunning(call: AcpToolCall): boolean {
	return !call.status || call.status === "pending" || call.status === "in_progress";
}

/** The one line a tool-call body is worth: what it touched, or what it said. */
function toolCallDetail(call: AcpToolCall): string {
	const locations = call.locations?.map((location) => location.path) ?? [];
	if (locations.length > 0) return locations.join(", ");
	return (call.content ?? []).map(contentLine).filter(Boolean).join("\n");
}

function contentLine(content: AcpToolCallContent): string {
	if (content.type === "diff") return "changes" in content ? diffChangePaths(content).join(", ") : content.path;
	// The terminal disclosure shows the command and its output.
	if (content.type === "terminal") return "";
	return content.content.type === "text"
		? content.content.text.replace(/^\[image\]$/gm, () =>
				t("chatImage.unavailable", "Image unavailable: the original could not be loaded or was not retained."),
			)
		: "";
}

function toolName(title: string): string {
	return title.split(/\s+-lc\s+|\s+-c\s+/, 1)[0];
}

const ToolActivity: Component<{
	calls: () => AcpToolCall[];
	observeDuration?: boolean;
	terminalAgent?: string;
	intent?: { title?: string | null; text: string };
	terminal?: (terminalId: string) => AcpTerminal | undefined;
	onCancelToolCall?: (toolCallId: string) => void;
}> = (props) => {
	const startedAt = performance.now();
	let finishedAt: number | undefined;
	let observedCount = 0;
	const status = () => {
		const calls = props.calls();
		if (calls.some((call) => call.status === "failed")) return "Failed";
		if (calls.some(isRunning)) return "Running";
		if (calls.some((call) => call.status === "paused")) return "Paused";
		return "Completed";
	};
	const duration = () => {
		const calls = props.calls();
		if (calls.length !== observedCount) {
			observedCount = calls.length;
			finishedAt = undefined;
		}
		if (calls.every((call) => !isRunning(call) && call.status !== "paused")) finishedAt ??= performance.now();
		const seconds = ((finishedAt ?? performance.now()) - startedAt) / 1000;
		return `${seconds.toFixed(1)}s`;
	};
	return (
		<details class={s.toolActivity}>
			<summary class={s.toolActivitySummary}>
				<span
					class={cx(
						s.toolCallStatusDot,
						status() === "Failed"
							? s.toolCallFailure
							: status() === "Running"
								? s.toolCallPending
								: status() === "Paused"
									? s.toolCallPaused
									: s.toolCallSuccess,
					)}
				/>
				<Show when={props.intent}>
					<span class={s.stepTitle}>{props.intent?.title ?? "Status"}</span>
					<span class={s.stepDescription}>{props.intent?.text}</span>
				</Show>
				<span class={s.toolCallCount}>
					{props.calls().length}{" "}
					{props.calls().every((call) => call.kind === "read")
						? props.calls().length === 1
							? "read"
							: "reads"
						: props.calls().length === 1
							? "tool call"
							: "tool calls"}{" "}
					›
				</span>
				<span class={s.toolActivityTitles} hidden={!!props.intent}>
					{props
						.calls()
						.slice(0, 2)
						.map((call) => (props.terminalAgent ? terminalToolTitle(call, props.terminalAgent) : toolName(call.title)))
						.join(" · ")}
					{props.calls().length > 2 ? " · …" : ""}
				</span>
				<span class={s.toolCallDuration}>
					<Show when={props.observeDuration !== false}>{duration()} observed · </Show>
					{status()}
				</span>
			</summary>
			<div class={s.toolActivityCalls}>
				<For each={props.calls()}>
					{(call) => (
						<details class={s.toolActivityCall}>
							<summary class={s.toolActivityCallSummary}>
								{/* Keyed on status so a settled call gets a fresh element: WebKit does not
								    restyle a closed <details>, so swapping the class there left the
								    pending pulse running on a completed dot (#1153-a8b8). */}
								<Show when={STATUS_CLASS[call.status ?? "pending"]} keyed>
									{(statusClass) => <span class={cx(s.toolCallStatusDot, statusClass)} />}
								</Show>
								<span class={s.toolCallName}>
									<ToolTitle title={call.title} />
								</span>
								<span class={s.toolCallDuration}>
									{call.kind ?? "other"} · {STATUS_LABEL[call.status ?? ""] ?? "Running"}
								</span>
								{/* ACP v2: only a call that advertised `capabilities.cancel` can be stopped alone. */}
								<Show when={props.onCancelToolCall && call.capabilities?.cancel && isRunning(call)}>
									<Button
										variant="ghost"
										size="compact"
										aria-label={`Stop tool call: ${call.title}`}
										onClick={(event) => {
											// The button is inside the summary: do not toggle the disclosure.
											event.preventDefault();
											props.onCancelToolCall?.(call.toolCallId);
										}}
									>
										Stop
									</Button>
								</Show>
							</summary>
							<Show when={props.terminalAgent ? toolCommand(call) : undefined}>
								{(command) => (
									<>
										<div class={cx(s.toolCallBody, s.toolCallCommand)}>{command().text}</div>
										<Show when={command().cut}>
											{(cut) => (
												<div class={s.toolCallCut}>
													{t("chatView.commandCut", "Cut: {shown} of {total} characters", {
														shown: cut().shown.toLocaleString(),
														total: cut().total.toLocaleString(),
													})}
												</div>
											)}
										</Show>
									</>
								)}
							</Show>
							<For each={call.content}>
								{(content) => <ToolCallContent content={content} terminal={props.terminal} />}
							</For>
							<Show when={toolCallDetail(call)}>
								<div class={s.toolCallBody}>
									{toolCallDetail(call)}
									<CopyButton label="Copy tool output" text={toolCallDetail(call)} />
								</div>
							</Show>
						</details>
					)}
				</For>
			</div>
		</details>
	);
};

/** Keep the first call as the stable row anchor; later calls belong to it. */
function activityRows(
	entries: AcpTranscriptEntry[],
	showSuggestions: boolean,
): {
	visible: AcpTranscriptEntry[];
	calls: Map<string, AcpToolCall[]>;
	refusals: Map<string, string>;
	intermediate: Set<string>;
	intents: Map<string, { title?: string | null; text: string }>;
	mergedIntents: Set<string>;
	/** Unmarked text at the end of the open turn: a later tool call can still make it intermediate. */
	tail: Set<string>;
} {
	const visible: AcpTranscriptEntry[] = [];
	const calls = new Map<string, AcpToolCall[]>();
	const refusals = new Map<string, string>();
	const intermediate = new Set<string>();
	const intents = new Map<string, { title?: string | null; text: string }>();
	const mergedIntents = new Set<string>();
	let pendingIntent: { id: string; title?: string | null; text: string } | undefined;
	// Assistant text of the open turn that no tool call has followed yet.
	let pendingText: string[] = [];
	let current: AcpToolCall[] | undefined;
	for (const entry of entries) {
		if (entry.kind === "agent") {
			const projected = projectChatProtocolText(entry.text);
			if (projected.intent) pendingIntent = { id: entry.id, ...projected.intent };
			if (!projected.body.trim() && !projected.intent && !(showSuggestions && projected.suggestions.length)) continue;
			if (!hasChatAnswerMarker(projected.body)) pendingText.push(entry.id);
		}
		if (entry.kind === "thought") continue;
		if (
			entry.kind === "freshStart" ||
			entry.kind === "user" ||
			entry.kind === "settled" ||
			entry.kind === "failed" ||
			visible.at(-1)?.inherited !== entry.inherited
		)
			current = undefined;
		if (entry.kind === "settled" && entry.stopReason === "refusal") {
			const reply: string[] = [];
			for (let i = visible.length - 1; i >= 0; i--) {
				const previous = visible[i];
				if (previous.kind === "user" || previous.kind === "settled" || previous.kind === "failed") break;
				if (previous.kind === "agent") {
					reply.unshift(previous.text);
					visible.splice(i, 1);
				}
			}
			refusals.set(entry.id, reply.join(" ").replace(/\s+/g, " ").trim());
		}
		if (entry.kind === "freshStart" || entry.kind === "user" || entry.kind === "settled" || entry.kind === "failed") {
			pendingText = [];
			pendingIntent = undefined;
		}
		if (entry.kind === "tool") {
			for (const id of pendingText) intermediate.add(id);
			pendingText = [];
			if (!current) {
				current = [];
				calls.set(entry.id, current);
				if (pendingIntent) {
					intents.set(entry.id, pendingIntent);
					mergedIntents.add(pendingIntent.id);
					pendingIntent = undefined;
				}
				visible.push(entry);
			}
			current.push(entry.call);
		} else {
			visible.push(entry);
		}
	}
	return { visible, calls, refusals, intermediate, intents, mergedIntents, tail: new Set(pendingText) };
}

export interface TranscriptSearchRef {
	open: () => void;
	/** Close Find and report whether it was open. */
	close: () => boolean;
}

export interface TranscriptProps {
	/** Namespace sent reply choices when one transcript switches conversations. */
	conversationId?: string | null;
	chatImageConnection?: string;
	resultFileWorkspaceRoot?: string;
	/** Terminal font zoom input; Chat keeps its own shared default type scale. */
	fontSize?: number;
	/** Let a host expose the existing follow state and jump action outside the transcript. */
	onAtBottomChange?: (atBottom: boolean) => void;
	/** True while the floating "New text below" badge is shown; hosts hide their own jump control meanwhile. */
	onNewTextBelowChange?: (visible: boolean) => void;
	onRegisterScrollToBottom?: (jump: (() => void) | undefined) => void;
	/** Terminal-only reading layout; the agent scopes Claude Bash descriptions. */
	terminalAgent?: string;
	/** Lets a containing terminal route its Find action to this transcript. */
	onSearchRef?: (ref: TranscriptSearchRef | undefined) => void;
	/** Constrain intrinsic content to the phone viewport. */
	mobile?: boolean;
	entries: () => AcpTranscriptEntry[];
	/** Commands that the session announces: a user message that starts with one is no file path. */
	commands?: () => readonly { name: string }[] | undefined;
	/** Transient public reasoning keeps the live working indicator visible. */
	reasoning?: () => string | null;
	/** Shown while a turn is running and nothing has streamed back yet. */
	busy: () => boolean;
	/** Drives the working indicator when set; defaults to `busy`. */
	working?: () => boolean;
	/** Accessible working text; defaults to Working… for AI Chat. */
	busyLabel?: string;
	/** History has no execution timestamps: never time it from the view's mount. */
	observeToolDuration?: boolean;
	/** ACP v2 agent-owned terminals of this conversation, by terminal id. */
	terminal?: (terminalId: string) => AcpTerminal | undefined;
	/** Stop one tool call that advertised `capabilities.cancel`; the turn goes on. */
	onCancelToolCall?: (toolCallId: string) => void;
	/** Opens Settings > AI Chat; offered under a failed turn that names a missing provider or model. */
	onSetupProvider?: () => void;
	/** ego's provider-retry line ("… retrying in 2s (attempt 2/6)"), shown instead of the pulse. */
	retry?: () => string | null;
	/** Provider of the session's ego model; a provider failure offers Renew only for its accounts. */
	egoProvider?: () => string | undefined;
	retryAction?: { run: () => Promise<void>; available: () => boolean; disabled: () => boolean };
	emptyMessage: string;
	setup?: JSX.Element;
	onOpenFile?: (href: string) => void | Promise<boolean | undefined> | Promise<void>;
	onOpenTable?: (source: string) => void;
	onClear?: () => void;
	canForkAtMessage?: () => boolean;
	onFork?: (messageId: string) => void;
	/** Host with a composer: quote reply and response feedback hand it text to draft (never sent). Absent hides both actions. */
	onQuote?: (quoted: string) => void;
	/** Host that can read a capped message back: its "… [truncated]" marker gets a button. */
	onShowFullText?: (messageId: string) => void;
	messageActions?: MessageActions;
	/** `open_result` opens its file. `answer` and `approve` have nothing to open: the open interaction is drawn at the end, and the transcript scrolls there. */
	onNoticeAction?: (action: AcpNoticeAction) => void;
	/** Draw assistant text that a tool call follows in the same turn as a muted status line. */
	muteIntermediate?: boolean;
	/** Absent for a read-only transcript: suggested replies are then not drawn. */
	/** `draft` is set on Alt+click: fill the composer instead of sending. */
	onSuggestion?: (text: string, options?: { draft: boolean }) => void;
	chooseSuggestion?: (offerId: string, text: string) => Promise<void>;
	suggestionReceipt?: (offerId: string) => AcpSuggestedReplyReceipt | undefined;
	/** Only backend-owned PTY queue ids can be expedited or cancelled. */
	onSendPendingNow?: (commandId: number) => void;
	onCancelPending?: (commandId: number) => void;
	pendingAction?: boolean;
	/** Open questions, drawn at the end of the conversation they belong to. */
	children?: JSX.Element;
}

function copyMessage(text: string): void {
	void writeClipboard(text).catch((error) => appLogger.error("ai-chat", "Copy failed", error));
}

const CopyButton: Component<{ label: string; text: string }> = (props) => (
	<Button
		type="button"
		variant="ghost"
		size="compact"
		class={s.copyAction}
		aria-label={props.label}
		onClick={() => copyMessage(props.text)}
	>
		Copy
	</Button>
);

const LinkedPlainText: Component<{ text: string; onOpenFile?: (href: string) => void }> = (props) => {
	const parts = createMemo(() => {
		const source = props.text;
		const links = matchWebUrls(source).map((url) => ({ start: url.index, text: url.text, web: true }));
		for (const match of source.matchAll(filePathRegex())) {
			links.push({ start: match.index + match[0].indexOf(match[1]), text: match[1], web: false });
		}
		links.sort((a, b) => a.start - b.start);
		const segments: { text: string; web?: boolean; file?: boolean }[] = [];
		let end = 0;
		for (const link of links) {
			if (link.start < end) continue;
			segments.push({ text: source.slice(end, link.start) });
			segments.push({ text: link.text, web: link.web, file: !link.web });
			end = link.start + link.text.length;
		}
		segments.push({ text: source.slice(end) });
		return segments;
	});
	return (
		<For each={parts()}>
			{(part) =>
				part.web ? (
					<a
						href={part.text}
						data-tuic-href={part.text}
						onClick={(event) => {
							event.preventDefault();
							handleOpenUrl(part.text);
						}}
					>
						{part.text}
					</a>
				) : part.file ? (
					<a
						href={part.text}
						onClick={(event) => {
							event.preventDefault();
							props.onOpenFile?.(part.text);
						}}
					>
						{part.text}
					</a>
				) : (
					part.text
				)
			}
		</For>
	);
};

/** A long card (for example the compaction summary) shows its first line; the rest stays one click away. */
const NoticeBody: Component<{ text: string }> = (props) => {
	const split = createMemo(() => {
		const text = props.text.trim();
		const end = text.indexOf("\n");
		return end < 0 ? { head: text, rest: "" } : { head: text.slice(0, end), rest: text.slice(end + 1).trim() };
	});
	return (
		<Show when={split().rest} fallback={<div class={s.noticeBody}>{split().head}</div>}>
			<Disclosure class={s.noticeDetails} summaryClass={s.noticeBody} summary={split().head}>
				<div class={s.noticeBody}>{split().rest}</div>
			</Disclosure>
		</Show>
	);
};

/** These exact harness turns are not words typed by the person reading the chat. */
function isHarnessNotice(text: string): boolean {
	return (
		/^\[TUIC\] message available — read it with: agent action=inbox\s*$/.test(text.trim()) ||
		text.trim() === "[Request interrupted by user for tool use]" ||
		text.trim() === "[Request interrupted by user]"
	);
}

const UserText: Component<{
	text: string;
	commands?: TranscriptProps["commands"];
	onOpenFile?: (href: string) => void;
}> = (props) => {
	const command = createMemo(() => {
		const typed = /^\s*\/(\S+)/.exec(props.text);
		return typed && props.commands?.()?.some((offer) => offer.name === typed[1]) ? typed[0] : "";
	});
	const parts = createMemo(() => {
		const parts: { text: string; image?: string }[] = [];
		let end = command().length;
		for (const match of props.text.matchAll(/\[Image #(\d+)\](?:\s*\[image\])?|\[image\]/g)) {
			parts.push({ text: props.text.slice(end, match.index) });
			parts.push({
				text: match[1] ? `Image ${match[1]}` : "Image",
				image: match[1] ? `Image attachment ${match[1]}` : "Image attachment",
			});
			end = match.index + match[0].length;
		}
		parts.push({ text: props.text.slice(end) });
		return parts;
	});
	return (
		<>
			{command()}
			<For each={parts()}>
				{(part) =>
					part.image ? (
						<span class={s.attachmentChip} role="img" aria-label={part.image}>
							{part.text}
						</span>
					) : (
						<LinkedPlainText text={part.text} onOpenFile={props.onOpenFile} />
					)
				}
			</For>
		</>
	);
};

/** Reuse the terminal's answer marker ranges after Markdown has rendered.
 * An answer spans the blocks the grid highlights (`answerBlockRanges`); the 💬 glyph is
 * dropped from each marked paragraph, which keeps `data-tuic-answer-start` so a later pass
 * still finds it. Code examples and quotations keep their literal marker; stored/copy text stays intact. */
function highlightAnswers(container: HTMLDivElement | undefined, outerRail: boolean): void {
	// Committed Markdown segments retain their DOM between streaming updates, and so do
	// our presentation wrappers whose members the next pass derives unchanged: a streamed
	// tail moves no committed DOM. Only a wrapper whose members changed is unwrapped.
	const oldRegions = Array.from(container?.querySelectorAll<HTMLElement>("[data-tuic-answer-region]") ?? []);
	const segmentOf = (element: HTMLElement) =>
		element.closest("[data-tuic-answer-region]")?.parentElement ?? element.parentElement;
	const elements = Array.from(container?.querySelectorAll<HTMLElement>(":scope > div > *") ?? [])
		.flatMap((element) => (element.hasAttribute("data-tuic-answer-region") ? Array.from(element.children) : [element]))
		.flatMap((element) =>
			element.tagName === "P" ? markAnswerParagraph(element as HTMLElement) : [element as HTMLElement],
		);
	const blocks: ChatBlock[] = elements.map((element) => {
		const text = element.textContent ?? "";
		const paragraph = element.tagName === "P";
		return {
			kind: paragraph ? "paragraph" : element.tagName === "PRE" ? "code" : "other",
			text,
			marker: paragraph && element.hasAttribute("data-tuic-answer-start"),
		};
	});
	for (const element of elements) {
		element.removeAttribute("data-tuic-answer");
		element.removeAttribute("data-tuic-answer-region-start");
	}
	for (const [first, last] of answerBlockRanges(blocks)) {
		elements[first].setAttribute("data-tuic-answer-region-start", "");
		for (let index = first; index <= last; index++)
			elements[index].setAttribute("data-tuic-answer", index === last ? "end" : "");
	}
	// A list answer belongs to the item, not its entire UL/OL (which may also
	// contain unmarked siblings). A paragraph answer above a list still owns it.
	for (const item of container?.querySelectorAll<HTMLElement>("li") ?? []) {
		if (item.closest("blockquote, pre")) continue;
		if (!item.hasAttribute("data-tuic-answer-start") && !stripRenderedAnswerMarkers(item)) continue;
		item.setAttribute("data-tuic-answer-start", "");
		if (!item.parentElement?.closest("[data-tuic-answer]")) {
			item.setAttribute("data-tuic-answer-region-start", "");
			item.setAttribute("data-tuic-answer", "end");
		}
	}
	// When every top-level item is an answer, the list owns the rule and its
	// marker gutter, just like a list continuing an answer paragraph.
	for (const list of elements.filter((element) => /^(UL|OL)$/.test(element.tagName))) {
		const items = Array.from(list.children);
		if (!items.length || !items.every((item) => item.hasAttribute("data-tuic-answer"))) continue;
		list.setAttribute("data-tuic-answer-region-start", "");
		list.setAttribute("data-tuic-answer", "end");
		for (const item of items) {
			item.removeAttribute("data-tuic-answer-region-start");
			item.removeAttribute("data-tuic-answer");
		}
	}
	if (!outerRail) return;
	// Scope stays on the original blocks/items. A list is atomic visual context:
	// even a nested answer puts the rail outside the outermost list, without
	// turning its unmarked siblings into answers or splitting its numbering.
	const ruled = elements.map(
		(element) => element.hasAttribute("data-tuic-answer") || !!element.querySelector("[data-tuic-answer]"),
	);
	const segments = elements.map(segmentOf);
	const groups: { members: HTMLElement[]; end: boolean }[] = [];
	let current: (typeof groups)[number] | undefined;
	for (const [index, element] of elements.entries()) {
		if (!ruled[index]) {
			current = undefined;
			continue;
		}
		// Never move content across ContentRenderer's independently updated
		// segments. Adjacent fragments join visually, including their spacing.
		if (!current || segments[index - 1] !== segments[index]) {
			current = { members: [], end: false };
			groups.push(current);
		}
		current.members.push(element);
		current.end = !ruled[index + 1];
	}
	const kept = new Set<HTMLElement>();
	for (const { members, end } of groups) {
		const region = members[0].parentElement;
		const same =
			region?.hasAttribute("data-tuic-answer-region") &&
			region.children.length === members.length &&
			members.every((member, i) => region.children[i] === member);
		if (!same || !region) continue;
		region.setAttribute("data-tuic-answer-region", end ? "end" : "");
		kept.add(region);
	}
	for (const region of oldRegions) if (!kept.has(region)) region.replaceWith(...region.childNodes);
	for (const { members, end } of groups) {
		if (kept.has(members[0].parentElement as HTMLElement)) continue;
		const region = document.createElement("div");
		region.setAttribute("data-tuic-answer-region", end ? "end" : "");
		members[0].before(region);
		region.append(...members);
	}
}

/** Visit an item's own prose, never the text of an example or nested item. */
function proseNodes(head: HTMLElement): TreeWalker {
	return document.createTreeWalker(head, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT, (node) => {
		if (node.nodeType === Node.TEXT_NODE) return NodeFilter.FILTER_ACCEPT;
		const tag = (node as Element).tagName;
		if (/^(CODE|PRE|BLOCKQUOTE|UL|OL)$/.test(tag)) return NodeFilter.FILTER_REJECT;
		return tag === "BR" ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP;
	});
}

/** Leave lines before the first marker outside the rail. Later lines continue the answer. */
function markAnswerParagraph(paragraph: HTMLElement): HTMLElement[] {
	if (paragraph.hasAttribute("data-tuic-answer-start")) return [paragraph];
	const walker = proseNodes(paragraph);
	let previousBreak: ChildNode | undefined;
	let answer = paragraph;
	while (walker.nextNode()) {
		const node = walker.currentNode;
		if (node.nodeType === Node.ELEMENT_NODE) previousBreak = node as ChildNode;
		else if (node.textContent?.includes("💬")) {
			if (previousBreak) {
				const tail = document.createRange();
				tail.setStartAfter(previousBreak);
				tail.setEnd(paragraph, paragraph.childNodes.length);
				answer = document.createElement("p");
				answer.append(tail.extractContents());
				paragraph.after(answer);
				previousBreak.remove();
			}
			break;
		}
	}
	if (stripRenderedAnswerMarkers(answer)) answer.setAttribute("data-tuic-answer-start", "");
	return answer === paragraph ? [paragraph] : [paragraph, answer];
}

function stripRenderedAnswerMarkers(head: HTMLElement): boolean {
	const walker = proseNodes(head);
	let marked = false;
	let lineStart = true;
	let trailingSpace = false;
	while (walker.nextNode()) {
		const node = walker.currentNode;
		if (node.nodeType === Node.ELEMENT_NODE) {
			lineStart = true;
			trailingSpace = false;
			continue;
		}
		const text = node.textContent ?? "";
		if (text.includes("💬")) {
			const prose = lineStart ? text.replace(REPLY_BULLET_BEFORE_ANSWER_RE, "") : text;
			node.textContent = prose.replace(/💬[\t ]*/gu, (marker, offset) => {
				const hasSpace = offset ? /[\t ]$/.test(prose.slice(0, offset)) : lineStart || trailingSpace;
				return hasSpace ? "" : marker.slice("💬".length);
			});
			marked = true;
		}
		if (node.textContent?.trim()) lineStart = false;
		if (node.textContent) trailingSpace = /[\t ]$/.test(node.textContent);
	}
	return marked;
}

export const Transcript: Component<TranscriptProps> = (props) => {
	const [sentChoices, setSentChoices] = createSignal(new Set<string>());
	const choicesKey = (id: string) => JSON.stringify([props.conversationId, id]);
	function sendChoices(id: string, text: string) {
		const key = choicesKey(id);
		if (sentChoices().has(key) || !props.onSuggestion) return;
		setSentChoices((current) => new Set(current).add(key));
		props.onSuggestion(text);
	}
	const reasoning = () => props.reasoning?.() ?? null;
	const activity = createMemo(() => {
		const activity = activityRows(props.entries(), !!props.onSuggestion);
		if (props.terminalAgent) {
			activity.visible = terminalAnswerRows(activity.visible, activity.intermediate);
			activity.mergedIntents.clear();
		}
		return activity;
	});
	const [choosingSuggestion, setChoosingSuggestion] = createSignal<string>();
	const latestAnswerId = createMemo(
		() =>
			props.entries().findLast((entry) => {
				if (entry.kind !== "agent" || entry.historical) return false;
				const projected = projectChatProtocolText(entry.text);
				return !!projected.body.trim() || projected.suggestions.length > 0;
			})?.id,
	);
	const firstLocalId = createMemo(() =>
		activity().visible.some((entry) => entry.inherited)
			? activity().visible.find((entry) => !entry.inherited)?.id
			: undefined,
	);
	const [finding, setFinding] = createSignal(false);
	const [query, setQuery] = createSignal("");
	let container: HTMLDivElement | undefined;
	let transcriptContent: HTMLDivElement | undefined;
	let searchInput: HTMLInputElement | undefined;
	let matchIndex = -1;
	let stickToBottom = true;
	let touchActive = false;
	let selectionPointerDown = false;
	let selectionFollowPending = false;
	let lastScrollTop = 0;
	const [newTextBelow, setNewTextBelow] = createSignal(false);
	createEffect(() => props.onNewTextBelowChange?.(newTextBelow() && transcriptPreferences.enabled()));
	const followBottom = () => {
		if (!container || !stickToBottom || touchActive) return;
		if (selectionPointerDown || hasTranscriptSelection()) {
			selectionFollowPending = true;
			return;
		}
		container.scrollTop = container.scrollHeight;
		lastScrollTop = container.scrollTop;
		props.onAtBottomChange?.(true);
	};
	onMount(() => {
		if (!container || !transcriptContent || typeof ResizeObserver === "undefined") return;
		const observer = new ResizeObserver(followBottom);
		observer.observe(container);
		observer.observe(transcriptContent);
		onCleanup(() => observer.disconnect());
	});
	let previousContent = new Map<string, number>();
	createEffect(() => {
		props.busy();
		props.retry?.();
		reasoning();
		const content = new Map(
			props
				.entries()
				.map((entry): [string, number] => [
					entry.id,
					"text" in entry ? entry.text.length : entry.kind === "tool" ? toolCallDetail(entry.call).length : 0,
				]),
		);
		const sameConversation = [...previousContent.keys()].some((id) => content.has(id));
		const grew = [...content].some(
			([id, length]) => !previousContent.has(id) || length > (previousContent.get(id) ?? 0),
		);
		if (!sameConversation || !transcriptPreferences.enabled()) setNewTextBelow(false);
		else if (grew && !stickToBottom) setNewTextBelow(true);
		previousContent = content;
		queueMicrotask(followBottom);
	});
	const scrollToBottom = () => {
		stickToBottom = true;
		setNewTextBelow(false);
		if (container) {
			container.scrollTop = container.scrollHeight;
			lastScrollTop = container.scrollTop;
			props.onAtBottomChange?.(true);
		}
	};
	const hasTranscriptSelection = () => {
		const selected = window.getSelection();
		return !!selected && !selected.isCollapsed && !!selected.anchorNode && !!container?.contains(selected.anchorNode);
	};
	const resumeSelectionFollow = () => {
		if (!selectionFollowPending || selectionPointerDown || hasTranscriptSelection()) return;
		selectionFollowPending = false;
		if (stickToBottom && !touchActive) scrollToBottom();
	};
	const endSelectionPointer = () => {
		selectionPointerDown = false;
		resumeSelectionFollow();
	};
	document.addEventListener("mouseup", endSelectionPointer);
	document.addEventListener("selectionchange", resumeSelectionFollow);
	onCleanup(() => {
		document.removeEventListener("mouseup", endSelectionPointer);
		document.removeEventListener("selectionchange", resumeSelectionFollow);
	});
	props.onRegisterScrollToBottom?.(scrollToBottom);
	onCleanup(() => props.onRegisterScrollToBottom?.(undefined));
	onCleanup(() => props.onNewTextBelowChange?.(false));
	const onTouchEnd = () => {
		touchActive = false;
		if (stickToBottom) scrollToBottom();
	};
	const onScroll = () => {
		if (!container) return;
		const atBottom = container.scrollHeight - container.clientHeight - container.scrollTop <= 1;
		if (atBottom) stickToBottom = true;
		else if (container.scrollTop < lastScrollTop) stickToBottom = false;
		lastScrollTop = container.scrollTop;
		// Report the detach, not the geometry: a follower briefly short of a grown
		// bottom would flash the mobile jump button, and iOS WebKit drops a tap's
		// click when an actionable element appears during it.
		props.onAtBottomChange?.(stickToBottom);
		if (stickToBottom) setNewTextBelow(false);
	};

	const runNoticeAction = (action: AcpNoticeAction) => {
		if (action.kind !== "open_result" && container) {
			scrollToBottom();
		}
		props.onNoticeAction?.(action);
	};
	const clearSearchSelection = () => {
		const selection = window.getSelection();
		if (!container || !selection?.rangeCount) return;
		const owner = selection.getRangeAt(0).commonAncestorContainer;
		// The find field lives inside the container: its own caret range is not a match highlight, and
		// removing it takes the caret away from the field mid-keystroke.
		if (container.contains(owner) && !searchInput?.parentElement?.contains(owner)) {
			selection.removeAllRanges();
		}
	};
	const openSearch = () => {
		setFinding(true);
		queueMicrotask(() => {
			if (!finding() || !searchInput?.isConnected) return;
			searchInput.focus();
			searchInput.select();
		});
	};
	const closeSearch = () => {
		const wasOpen = finding();
		if (!wasOpen) return false;
		clearSearchSelection();
		setFinding(false);
		matchIndex = -1;
		return wasOpen;
	};
	props.onSearchRef?.({ open: openSearch, close: closeSearch });
	onCleanup(() => {
		clearSearchSelection();
		props.onSearchRef?.(undefined);
	});
	const findNext = (direction = 1) => {
		if (!container || !query()) return;
		const pattern = new RegExp(query().replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "giu");
		const matches: Range[] = [];
		const blocks: {
			element: Element | null;
			text: string;
			offsets: { node: Node; start: number; end: number; endNode?: Node }[];
		}[] = [];
		let current: (typeof blocks)[number] | undefined;
		const walker = document.createTreeWalker(container, NodeFilter.SHOW_TEXT);
		while (walker.nextNode()) {
			const node = walker.currentNode;
			const parent = node.parentElement;
			let hidden = false;
			for (
				let disclosure = parent?.closest("details:not([open])");
				disclosure;
				disclosure = disclosure.parentElement?.closest("details:not([open])")
			) {
				if (!disclosure.querySelector(":scope > summary")?.contains(node)) hidden = true;
			}
			if (hidden || parent?.closest("button, input, ." + s.findBar.split(" ").join("."))) {
				current = undefined;
				continue;
			}
			// Inline Markdown belongs to one searchable block, but separate messages,
			// paragraphs and table cells must never produce a synthetic phrase.
			const element = parent?.closest("p, h1, h2, h3, h4, h5, h6, pre, li, td, th, div, summary, blockquote") ?? null;
			if (!current || current.element !== element) {
				current = { element, text: "", offsets: [] };
				blocks.push(current);
			}
			let preformatted = !!parent?.closest("pre");
			for (let ancestor = parent; ancestor && !preformatted; ancestor = ancestor.parentElement) {
				const whitespace = getComputedStyle(ancestor).whiteSpace;
				preformatted = whitespace.startsWith("pre") || whitespace === "break-spaces";
			}
			const text = node.textContent ?? "";
			for (let offset = 0; offset < text.length; offset++) {
				// CSS collapses ASCII whitespace across inline nodes in normal prose.
				const character = !preformatted && /[ \t\r\n\f]/.test(text[offset]) ? " " : text[offset];
				if (!preformatted && character === " " && current.text.endsWith(" ")) {
					const previous = current.offsets.at(-1)!;
					previous.end = offset + 1;
					// A collapsed run can span nodes; retain its final DOM endpoint.
					previous.endNode = node;
					continue;
				}
				current.text += character;
				current.offsets.push({ node, start: offset, end: offset + 1 });
			}
		}
		for (const block of blocks) {
			for (const match of block.text.matchAll(pattern)) {
				const first = block.offsets[match.index];
				const last = block.offsets[match.index + match[0].length - 1];
				if (!first || !last) continue;
				const range = document.createRange();
				range.setStart(first.node, first.start);
				range.setEnd(last.endNode ?? last.node, last.end);
				matches.push(range);
			}
		}
		clearSearchSelection();
		if (!matches.length) return;
		matchIndex =
			matchIndex < 0
				? direction < 0
					? matches.length - 1
					: 0
				: (matchIndex + direction + matches.length) % matches.length;
		stickToBottom = false;
		setNewTextBelow(false);
		const selection = window.getSelection();
		selection?.removeAllRanges();
		selection?.addRange(matches[matchIndex]);
		matches[matchIndex].startContainer.parentElement?.scrollIntoView?.({ block: "center" });
	};
	const onKeyDown = (event: KeyboardEvent) => {
		if (event.key === "Escape" && finding()) {
			event.preventDefault();
			event.stopPropagation();
			closeSearch();
			return;
		}
		if (!(event.metaKey || event.ctrlKey) || event.shiftKey || event.altKey) return;
		if (event.target instanceof HTMLElement && event.target.closest("input, textarea, [contenteditable='true']"))
			return;
		const key = event.key.toLowerCase();
		if (key === "a" && container) {
			event.preventDefault();
			event.stopPropagation();
			const range = document.createRange();
			range.selectNodeContents(container);
			window.getSelection()?.removeAllRanges();
			window.getSelection()?.addRange(range);
		} else if (key === "c" && container) {
			const selection = window.getSelection();
			if (!selection?.rangeCount || !container.contains(selection.getRangeAt(0).commonAncestorContainer)) return;
			const selected = selection.toString();
			if (!selected) return;
			event.preventDefault();
			event.stopPropagation();
			void writeClipboard(selected).catch((error) => appLogger.error("ai-chat", "Copy failed", error));
		} else if (key === "f") {
			event.preventDefault();
			event.stopPropagation();
			openSearch();
		} else if (key === "k") {
			event.preventDefault();
			event.stopPropagation();
			props.onClear?.();
		}
	};
	return (
		<div
			class={s.transcriptViewport}
			data-chat-typography={props.mobile ? undefined : ""}
			style={{
				"--chat-zoom-step":
					props.fontSize !== undefined ? `${props.fontSize - settingsStore.state.defaultFontSize}px` : "0px",
			}}
		>
			<div
				class={cx(s.messageList, props.mobile && s.mobileTranscript)}
				ref={container}
				aria-label="Chat transcript"
				data-terminal-chat={props.terminalAgent ? "" : undefined}
				tabIndex={0}
				onKeyDown={onKeyDown}
				onScroll={onScroll}
				onMouseDown={(event) => {
					if (event.button === 0) selectionPointerDown = true;
				}}
				onTouchStart={() => {
					touchActive = true;
				}}
				onTouchEnd={onTouchEnd}
				onTouchCancel={onTouchEnd}
			>
				<div ref={transcriptContent} class={s.transcriptContent}>
					<Show when={finding()}>
						<div class={s.findBar}>
							<Input
								ref={searchInput}
								aria-label="Find in chat"
								value={query()}
								onInput={(event) => {
									clearSearchSelection();
									setQuery(event.currentTarget.value);
									matchIndex = -1;
								}}
								onKeyDown={(event) => {
									if (event.key === "Enter") {
										event.preventDefault();
										event.stopPropagation();
										findNext(event.shiftKey ? -1 : 1);
									}
									if (event.key === "Escape") {
										event.preventDefault();
										event.stopPropagation();
										closeSearch();
									}
								}}
							/>
							<Button type="button" onClick={() => findNext(-1)}>
								Previous
							</Button>
							<Button type="button" onClick={() => findNext()}>
								Next
							</Button>
							<Button type="button" shape="icon" aria-label="Close chat search" onClick={closeSearch}>
								<svg width="12" height="12" viewBox="0 0 12 12" fill="currentColor" aria-hidden="true">
									<path d="M2.8 2l3.2 3.2L9.2 2l.8.8L6.8 6l3.2 3.2-.8.8L6 6.8 2.8 10l-.8-.8L5.2 6 2 2.8z" />
								</svg>
							</Button>
						</div>
					</Show>
					{props.setup}
					<Show
						when={props.entries().length > 0}
						fallback={
							<Show when={!props.setup}>
								<div class={s.emptyState}>{props.emptyMessage}</div>
							</Show>
						}
					>
						<Show when={props.entries()[0]?.inherited}>
							<div class={s.historyBoundary}>Inherited history</div>
						</Show>
						<For each={activity().visible}>
							{(entry) => (
								<>
									<Show when={entry.id === firstLocalId()}>
										<div class={s.historyBoundary} role="separator" aria-label="Inherited history ends">
											This conversation
										</div>
									</Show>
									<Switch>
										<Match when={entry.kind === "historyMarker" && entry}>
											{(marker) => (
												<div class={s.historyBoundary} role="separator" aria-label={marker().text}>
													{marker().text}
												</div>
											)}
										</Match>
										<Match when={entry.kind === "freshStart" && entry}>
											{(boundary) => (
												<div class={s.freshStartBoundary}>
													<time dateTime={new Date(boundary().at).toISOString()}>
														{new Date(boundary().at).toLocaleString()}
													</time>
													<div role="separator" aria-label="Fresh start: earlier messages are not sent to the agent">
														<span>
															<strong>Fresh start</strong> · Messages above this line aren’t sent to the agent
														</span>
													</div>
												</div>
											)}
										</Match>
										<Match when={entry.kind === "user" && entry}>
											{(user) => {
												const [reviewSubmission, setReviewSubmission] = createSignal(false);
												const uncertain = () => user().delivery?.state === "uncertain";
												return (
													<Show
														when={!isHarnessNotice(user().text)}
														fallback={
															<Show when={!props.terminalAgent || !user().text.trim().startsWith("[TUIC]")}>
																<div class={s.systemNotice} role="note" title={user().text}>
																	{user().text}
																</div>
															</Show>
														}
													>
														<div
															class={uncertain() ? s.deliveryReceipt : s.userMsg}
															data-pending={user().pending || undefined}
															data-delivery={user().delivery?.state}
															aria-label={user().pending ? "Pending prompt" : undefined}
														>
															<Show when={user().pending}>
																<span class={s.pendingLabel}>Pending</span>
															</Show>
															<Show when={!uncertain() || reviewSubmission()}>
																<PromptContent
																	text={user().text}
																	images={user().images}
																	prose={(text) => (
																		<Show
																			when={props.terminalAgent}
																			fallback={
																				<UserText text={text} commands={props.commands} onOpenFile={props.onOpenFile} />
																			}
																		>
																			<TerminalUserText
																				text={text}
																				prose={(prose) => <UserText text={prose} onOpenFile={props.onOpenFile} />}
																			/>
																		</Show>
																	)}
																/>
															</Show>
															<Show when={user().acceptedDuringTurn}>
																<span class={s.pendingLabel} role="status">
																	{t("aiChat.correction.currentTurn", "Delivered in this turn")}
																</span>
															</Show>
															<Show when={user().delivery}>
																{(delivery) => (
																	<>
																		<Show when={!uncertain() || reviewSubmission()}>
																			<For each={delivery().files}>
																				{(file) => <span class={s.pendingLabel}>{file}</span>}
																			</For>
																		</Show>
																		<Show when={delivery().state !== "confirmed"}>
																			<div class={s.deliveryStatus}>
																				<span class={s.pendingLabel} role="status">
																					<Switch>
																						<Match when={delivery().state === "sending"}>
																							{delivery().correction
																								? t("aiChat.correction.queued", "Queued")
																								: "Sending…"}
																						</Match>
																						<Match when={delivery().state === "uncertain"}>
																							Delivery not confirmed. Dismissal does not cancel the send.
																						</Match>
																						<Match when={delivery().state === "failed"}>
																							{delivery().correction
																								? t("aiChat.correction.notDelivered", "Not delivered.")
																								: "Send failed."}{" "}
																							{delivery().failure ?? "Submission could not complete."} Check the
																							conversation before retrying.
																						</Match>
																					</Switch>
																				</span>
																				<Show when={delivery().state === "uncertain"}>
																					<Button
																						type="button"
																						variant="ghost"
																						size="compact"
																						aria-expanded={reviewSubmission()}
																						onClick={() => setReviewSubmission(!reviewSubmission())}
																					>
																						{reviewSubmission()
																							? "Hide original submission"
																							: "View original submission"}
																					</Button>

																					<Button
																						type="button"
																						variant="ghost"
																						size="compact"
																						aria-label={`Dismiss receipt for ${user().text}`}
																						onClick={delivery().dismiss}
																					>
																						Dismiss receipt
																					</Button>
																				</Show>
																				<Show when={delivery().state === "failed"}>
																					<Button
																						type="button"
																						variant="ghost"
																						size="compact"
																						aria-label={
																							delivery().correction
																								? t("aiChat.correction.resendLabel", "Resend {message}", {
																										message: user().text,
																									})
																								: `Retry sending ${user().text}`
																						}
																						onClick={delivery().retry}
																					>
																						{delivery().correction ? t("aiChat.correction.resend", "Resend") : "Retry"}
																					</Button>
																				</Show>
																			</div>
																		</Show>
																	</>
																)}
															</Show>
															<Show when={user().queuedCommandId != null}>
																<span class={s.pendingActions}>
																	<Show when={props.onSendPendingNow && user().sendNow}>
																		<Button
																			variant="ghost"
																			size="compact"
																			shape="icon"
																			aria-label={SEND_NOW_LABEL[user().sendNow!]}
																			title={SEND_NOW_LABEL[user().sendNow!]}
																			disabled={props.pendingAction}
																			onClick={() => props.onSendPendingNow?.(user().queuedCommandId!)}
																		>
																			<svg
																				aria-hidden="true"
																				width="16"
																				height="16"
																				viewBox="0 0 24 24"
																				fill="currentColor"
																			>
																				<path d="M19 4h2v7a5 5 0 0 1-5 5H6.8l3.6 3.6L9 21l-6-6 6-6 1.4 1.4L6.8 14H16a3 3 0 0 0 3-3z" />
																			</svg>
																		</Button>
																	</Show>
																	<Show when={props.onCancelPending}>
																		<Button
																			variant="ghost"
																			size="compact"
																			shape="icon"
																			aria-label="Cancel pending prompt"
																			title="Cancel pending prompt"
																			disabled={props.pendingAction}
																			onClick={() => props.onCancelPending?.(user().queuedCommandId!)}
																		>
																			×
																		</Button>
																	</Show>
																</span>
															</Show>
															<Show when={!uncertain()}>
																<TruncatedTextAction
																	text={user().text}
																	messageId={user().messageId}
																	onShow={props.onShowFullText}
																/>
																<MessageMenu
																	role="user"
																	onCopy={() => copyMessage(user().originalText ?? user().text)}
																	onReply={props.onQuote ? () => props.onQuote?.(quoteMessage(user().text)) : undefined}
																/>
															</Show>
														</div>
													</Show>
												);
											}}
										</Match>
										<Match when={entry.kind === "agent" && entry}>
											{(agent) => {
												const projected = createMemo(() => projectChatProtocolText(agent().text));
												const result = createMemo(() => projectChatResultFiles(projected().body));
												const intermediate = () =>
													props.muteIntermediate !== false && activity().intermediate.has(agent().id);
												// While the turn works, unmarked trailing text is usually a status line that the
												// next tool call demotes; a card now would shift it in and out on every step.
												const tentative = () =>
													(props.working ?? props.busy)() &&
													activity().tail.has(agent().id) &&
													!hasChatAnswerMarker(projected().body);
												let content: HTMLDivElement | undefined;
												const [rawShown, setRawShown] = createSignal(false);
												const messageActions = createMemo(() => {
													const actions = props.messageActions;
													const messageId = agent().messageId;
													if (!actions || !messageId) return undefined;
													const text = stripChatAnswerMarkers(agent().text);
													return {
														reactions: actions.reactions()[messageId] ?? [],
														disabled: props.busy() && latestAnswerId() === agent().id,
														onReact: (reaction: MessageActionReaction, remove: boolean) =>
															actions.send(messageId, text, { kind: "reaction", reaction, remove }),
														onComment: (comment: string) => actions.send(messageId, text, { kind: "comment", comment }),
													};
												});
												createEffect(() => {
													projected().body;
													if (!rawShown()) queueMicrotask(() => highlightAnswers(content, !!props.terminalAgent));
												});
												return (
													<Show
														when={
															projected().body.trim() ||
															(projected().intent && !activity().mergedIntents.has(agent().id)) ||
															(props.onSuggestion &&
																latestAnswerId() === agent().id &&
																projected().suggestions.length > 0)
														}
													>
														<div
															class={cx(s.assistantMsg, intermediate() && s.intermediateMsg)}
															data-intermediate={intermediate() ? "" : undefined}
															data-answer-card={
																props.terminalAgent &&
																!activity().intermediate.has(agent().id) &&
																!tentative() &&
																projected().body.trim()
																	? ""
																	: undefined
															}
														>
															<Show
																when={
																	projected().intent && !activity().mergedIntents.has(agent().id)
																		? projected().intent
																		: undefined
																}
															>
																{(intent) => (
																	<div class={s.agentIntent} aria-label="Agent intent">
																		<span>{intent().title ?? "Status"}</span>
																		{intent().text}
																	</div>
																)}
															</Show>
															<ReplyChoices
																source={result().body}
																sent={sentChoices().has(choicesKey(agent().id))}
																onSend={
																	!props.terminalAgent && props.onSuggestion
																		? (text) => sendChoices(agent().id, text)
																		: undefined
																}
															>
																<Show when={projected().body && rawShown()}>
																	<pre class={s.rawMarkdown} aria-label="Raw Markdown">
																		{stripChatAnswerMarkers(agent().text)}
																	</pre>
																</Show>
																<Show when={result().body.trim() && !rawShown()}>
																	<ContentRenderer
																		contentRef={(element) => {
																			content = element;
																		}}
																		content={result().body}
																		chatImages
																		chatImageConnection={props.chatImageConnection}
																		chatImageReviewScope={
																			!props.terminalAgent && props.conversationId && agent().messageId
																				? JSON.stringify([props.conversationId, agent().messageId])
																				: undefined
																		}
																		incremental={true}
																		untrustedContent={true}
																		tableActions={
																			!props.terminalAgent && props.onOpenTable
																				? {
																						copy: (source) =>
																							void writeClipboard(source).catch((error) =>
																								appLogger.error("ai-chat", "Copy failed", error),
																							),
																						open: props.onOpenTable,
																					}
																				: undefined
																		}
																		onLinkClick={props.onOpenFile}
																		autoLinkFiles={true}
																	/>
																</Show>
															</ReplyChoices>
															<Show when={!rawShown()}>
																<For each={result().paths}>
																	{(path) => (
																		<ChatResultFile
																			path={path}
																			connectionId={props.chatImageConnection}
																			workspaceRoot={props.resultFileWorkspaceRoot}
																			onOpen={props.onOpenFile}
																		/>
																	)}
																</For>
															</Show>
															<TruncatedTextAction
																text={agent().text}
																messageId={agent().messageId}
																onShow={props.onShowFullText}
															/>
															<div class={s.replyActions}>
																<MessageMenu
																	role="assistant"
																	actions={messageActions()}
																	onCopy={() => copyMessage(stripChatAnswerMarkers(agent().text))}
																	raw={{ shown: rawShown(), onToggle: () => setRawShown(!rawShown()) }}
																	onReply={
																		props.onQuote
																			? () => props.onQuote?.(quoteMessage(stripChatAnswerMarkers(agent().text)))
																			: undefined
																	}
																	onReact={
																		!agent().historical && !props.messageActions && props.onQuote && !props.busy()
																			? (reaction) =>
																					props.onQuote?.(
																						feedbackMessage(stripChatAnswerMarkers(agent().text), reaction),
																					)
																			: undefined
																	}
																/>
																<Show when={props.canForkAtMessage?.() && agent().messageId}>
																	<Button
																		type="button"
																		variant="ghost"
																		size="compact"
																		class={s.copyAction}
																		aria-label="Fork"
																		onClick={() => {
																			const id = agent().messageId;
																			if (id) props.onFork?.(id);
																		}}
																	>
																		Fork
																	</Button>
																</Show>
															</div>
															<Show
																when={props.suggestionReceipt?.(agent().messageId ?? "")}
																fallback={
																	<Show
																		when={
																			props.onSuggestion &&
																			latestAnswerId() === agent().id &&
																			projected().suggestions.length > 0
																		}
																	>
																		<div class={s.suggestedReplies} aria-label="Suggested replies">
																			<For each={projected().suggestions}>
																				{(item) => (
																					<Button
																						type="button"
																						disabled={
																							!!props.chooseSuggestion &&
																							(!agent().messageId || choosingSuggestion() === agent().messageId)
																						}
																						onClick={(event) => {
																							if (!props.chooseSuggestion) {
																								props.onSuggestion?.(item, { draft: event.altKey });
																								return;
																							}
																							const offer = agent().messageId;
																							if (!offer || choosingSuggestion() === offer) return;
																							setChoosingSuggestion(offer);
																							void props
																								.chooseSuggestion(offer, item)
																								.finally(() =>
																									setChoosingSuggestion((current) =>
																										current === offer ? undefined : current,
																									),
																								);
																						}}
																					>
																						{item}
																					</Button>
																				)}
																			</For>
																		</div>
																	</Show>
																}
															>
																{(choice) => (
																	<p role="status">
																		Chosen: {choice().text} · from {choice().source} ·{" "}
																		{new Date(choice().at).toLocaleTimeString(undefined, {
																			hour: "numeric",
																			minute: "2-digit",
																		})}
																	</p>
																)}
															</Show>
														</div>
													</Show>
												);
											}}
										</Match>
										<Match when={entry.kind === "notice" && entry}>
											{(notice) => (
												<div class={s.noticeCard} role="group" aria-label="Notice">
													<div class={s.noticeTitle}>
														{(notice().action && NOTICE_LABELS[notice().action!.kind].title) || "Notice"}
													</div>
													<NoticeBody text={notice().text} />
													<Show when={!notice().historical && notice().action}>
														{(action) => (
															<Button type="button" class={s.noticeAction} onClick={() => runNoticeAction(action())}>
																{NOTICE_LABELS[action().kind].button}
															</Button>
														)}
													</Show>
												</div>
											)}
										</Match>
										<Match when={entry.kind === "tool" && entry}>
											{(tool) => (
												<ToolActivity
													calls={() => activity().calls.get(tool().id) ?? []}
													intent={props.terminalAgent ? undefined : activity().intents.get(tool().id)}
													observeDuration={props.observeToolDuration}
													terminal={props.terminal}
													onCancelToolCall={tool().historical ? undefined : props.onCancelToolCall}
													terminalAgent={props.terminalAgent}
												/>
											)}
										</Match>
										<Match when={entry.kind === "plan" && entry.entries.length > 0 && entry}>
											{(plan) => (
												<div class={s.toolCallCard}>
													<div class={s.toolCallHeader}>
														<span class={s.toolCallName}>Plan</span>
													</div>
													<ul class={s.planList}>
														<For each={plan().entries}>
															{(step) => (
																<li
																	class={cx(
																		s.planItem,
																		step.status === "completed" && s.planItemDone,
																		step.status === "in_progress" && s.planItemActive,
																	)}
																>
																	<span>{step.status === "completed" ? "✓" : "•"}</span>
																	<span>{step.content}</span>
																</li>
															)}
														</For>
													</ul>
												</div>
											)}
										</Match>
										<Match when={entry.kind === "settled" && entry}>
											{(ended) => (
												<Show
													when={ended().stopReason === "refusal"}
													fallback={<div class={s.settledNote}>{settlement(ended().stopReason)}</div>}
												>
													<div class={s.noticeCard} role="group" aria-label="Agent refusal">
														{activity().refusals.get(ended().id) || settlement("refusal")}
													</div>
												</Show>
											)}
										</Match>
										<Match when={entry.kind === "failed" && entry}>
											{(failed) => (
												<div class={s.settledNote}>
													{failed().message}
													{/* Only the latest entry asks ego: replayed history must not run ego once per old failure. */}
													<Show
														when={
															failed().providerFailure &&
															props.entries().at(-1)?.id === failed().id &&
															props.egoProvider?.()
														}
													>
														{(provider) => <EgoRenewOffer provider={provider()} />}
													</Show>
													<Show when={props.onSetupProvider && isNoModelConfigured(failed().message)}>
														<div>
															<Button type="button" variant="primary" onClick={() => props.onSetupProvider?.()}>
																Set up provider and model
															</Button>
														</div>
													</Show>
												</div>
											)}
										</Match>
									</Switch>
								</>
							)}
						</For>
					</Show>
					<Show
						when={props.retry?.()}
						fallback={
							<Show when={reasoning() !== null || (props.working ?? props.busy)()}>
								<WorkingIndicator label={props.busyLabel} />
							</Show>
						}
					>
						{(retry) => (
							<div class={s.providerRetry}>
								<span role="status">{retry()}</span>
								<Show when={props.retryAction?.available()}>
									<Button
										size="compact"
										disabled={props.retryAction?.disabled()}
										onClick={() => void props.retryAction?.run()}
									>
										Retry now
									</Button>
								</Show>
							</div>
						)}
					</Show>
					{props.children}
				</div>
			</div>
			<Show when={newTextBelow() && transcriptPreferences.enabled()}>
				<Button type="button" class={s.newTextBadge} onClick={scrollToBottom}>
					<svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
						<path d="M7 2h2v8.2l3.6-3.6L14 8l-6 6-6-6 1.4-1.4L7 10.2z" />
					</svg>
					New text below
				</Button>
			</Show>
		</div>
	);
};
