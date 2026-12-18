import {
	type Component,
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
import { revealWaitingItem } from "../../hooks/useWaitingItems";
import { t } from "../../i18n";
import { agentsSection } from "../../stores/agentsSection";
import { aiChatRequestNavigation } from "../../stores/aiChatRequestNavigation";
import { botsUi } from "../../stores/botsUi";
import { githubPanelOpeners } from "../../stores/githubPanelOpeners";
import { inboxStore } from "../../stores/inbox";
import { mdTabsStore } from "../../stores/mdTabs";
import { terminalsStore } from "../../stores/terminals";
import { uiStore } from "../../stores/ui";
import { type BotSidebarRow, isFabbricaId, openFabbricaConsole, waitingItemsStore } from "../../stores/waitingItems";
import { workflowsUi } from "../../stores/workflowsUi";
import { cx } from "../../utils";
import { keyFor } from "../../utils/hotkey";
import { navigateToTerminal } from "../../utils/navigateToTerminal";
import { getRepoTextColor } from "../../utils/repoColor";
import { waitingAge } from "../../utils/waitingAge";
import { NativeAttentionActions } from "../shared/NativeAttentionActions";
import { OutsideRequestActions } from "../shared/OutsideRequestActions";
import { QuestionTicketActions, ResolvedBotQuestions } from "../shared/QuestionTicketActions";
import { TriggerAttentionActions } from "../shared/TriggerAttentionActions";
import s from "./AgentsSection.module.css";
import {
	type AgentRow,
	type AgentRowState,
	DELIVERED_TTL_MS,
	type NeedsYouItem,
	type PrInput,
	type PrReason,
	type WaitingInput,
} from "./agentsOverview";
import sidebarStyles from "./Sidebar.module.css";

const STATE_LABEL: Record<AgentRowState, () => string> = {
	waiting: () => t("agentsSection.state.waiting", "waiting on you"),
	blocked: () => t("agentsSection.state.blocked", "blocked"),
	stalled: () => t("agentsSection.state.stalled", "stalled"),
	working: () => t("agentsSection.state.working", "working"),
	idle: () => t("agentsSection.state.idle", "idle"),
	delivered: () => t("agentsSection.state.delivered", "delivered"),
};

const STATE_DESCRIPTION: Record<AgentRowState, string> = {
	waiting: "The agent has a question or approval that needs your answer.",
	blocked: "The agent cannot continue until a blocker is resolved.",
	stalled: "The agent has stopped making progress and may need attention.",
	working: "The agent is processing a request or running a tool.",
	idle: "The agent is ready for another prompt.",
	delivered: "Finished while not viewed. After you read it, this row leaves the list shortly; the terminal stays open.",
};

const PR_REASON_LABEL: Record<PrReason, () => string> = {
	"review-required": () => t("agentsSection.pr.review", "review requested"),
	"changes-requested": () => t("agentsSection.pr.changes", "changes requested"),
	"ci-failed": () => t("agentsSection.pr.ciFailed", "CI failed"),
	conflict: () => t("agentsSection.pr.conflict", "conflict"),
	ready: () => t("agentsSection.pr.ready", "ready to merge"),
	external: () => t("agentsSection.pr.external", "external PR needs triage"),
};

const WAITING_LABEL: Record<WaitingInput["kind"], () => string> = {
	bot: () => t("agentsSection.waiting.bot", "needs attention"),
	"manual-check": () => t("agentsSection.waiting.manualCheck", "manual check"),
	workflow: () => t("agentsSection.waiting.workflow", "workflow question"),
	fabbrica: () => t("agentsSection.waiting.fabbrica", "approval"),
	native: () => t("agentsSection.waiting.native", "native request"),
	trigger: () => t("agentsSection.waiting.trigger", "trigger failed"),
	"lost-worker": () => t("agentsSection.waiting.lostWorker", "worker lost"),
	question: () => t("agentsSection.waiting.question", "question"),
	"outside-request": () => t("agentsSection.waiting.outside", "outside request"),
};

/** Monochrome glyphs, one per Needs-you kind. */
const ICON: Record<"agent" | "report" | "pr" | "story" | "plan" | "issue" | "request" | WaitingInput["kind"], string> =
	{
		plan: "M3 1h10v14H3zm1 1v12h8V2zm1 2h6v1H5zm0 3h6v1H5zm0 3h6v1H5z",
		story: "M3 1h7l3 3v11H3zm1 1v12h8V5H9V2zm1 5h6v1H5zm0 3h6v1H5z",
		issue: "M8 1a7 7 0 1 1 0 14A7 7 0 0 1 8 1zm0 1a6 6 0 1 0 0 12A6 6 0 0 0 8 2zm-1 2h2v5H7zm0 6h2v2H7z",
		request: "M2 3h12v8H6l-3 3v-3H2z",
		bot: "M3 4h10v9H3zM7 1h2v3H7zM5 6h2v2H5zm4 0h2v2H9zM5 10h6v1H5z",
		agent: "M2 2h12v9H7l-3 3v-3H2zm1 1v7h2v1.6L6.6 10H13V3zm4.3 1.2h1.4v3.3H7.3zm0 4h1.4v1.3H7.3z",
		report: "M1 3h14v10H1zm1.2 1L8 8.2 13.8 4zM2 5.2V12h12V5.2L8 9.5z",
		pr: "M5 3a2 2 0 1 1-2.5 1.94V11a2 2 0 1 1-1 0V5A2 2 0 0 1 5 3zm6 0h1.5A1.5 1.5 0 0 1 14 4.5V11a2 2 0 1 1-1 0V4.5a.5.5 0 0 0-.5-.5H11v1.5L8.5 3.5 11 1.5z",
		"manual-check": "M3 2h10v12H3zm2 4 2 2 4-4-.7-.7L7 6.6 5.7 5.3z",
		workflow: "M2 2h4v4H2zm8 8h4v4h-4zM4 6h1v3h6v1H4z",
		fabbrica:
			"M8 1l6 2v4.5c0 3.4-2.5 6.3-6 7.5-3.5-1.2-6-4.1-6-7.5V3zm0 1.1L3 3.8v3.7c0 2.8 2 5.3 5 6.4 3-1.1 5-3.6 5-6.4V3.8zm2.6 3.5.7.7L7.5 10 5.2 7.7l.7-.7 1.6 1.6z",
		native: "M2 3h12v8H6l-3 3v-3H2z",
		trigger: "M7 2h2v7H7zm0 9h2v2H7z",
		"lost-worker": "M7 2h2v7H7zm0 9h2v2H7z",
		question: "M2 3h12v8H6l-3 3v-3H2z",
		"outside-request": "M2 3h12v8H6l-3 3v-3H2z",
	};

const Glyph: Component<{ kind: keyof typeof ICON }> = (props) => (
	<svg class={s.glyph} viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
		<path d={ICON[props.kind]} />
	</svg>
);

const age = (since: number | null) => (since ? waitingAge(since, agentsSection.now()) : "");

const Pill: Component<{ state: AgentRowState }> = (props) => (
	<span class={cx(s.pill, s[props.state])} title={STATE_DESCRIPTION[props.state]}>
		{STATE_LABEL[props.state]()}
	</span>
);

const PrLine: Component<{ pr: PrInput; onOpen: (pr: PrInput) => void; nested?: boolean }> = (props) => (
	<button
		type="button"
		data-control-layout="row"
		class={cx(s.row, props.nested ? s.prNested : s.flat)}
		data-testid="agents-pr-row"
		onClick={() => props.onOpen(props.pr)}
	>
		<span class={s.line1}>
			<Glyph kind="pr" />
			<span class={s.name}>{props.nested ? `#${props.pr.number} ${props.pr.title}` : props.pr.title}</span>
			<span class={cx(s.pill, s[`reason_${props.pr.reason}`])}>{PR_REASON_LABEL[props.pr.reason]()}</span>
		</span>
		<Show when={!props.nested}>
			<span class={s.line2}>
				<span class={s.where}>{`${props.pr.repoName} #${props.pr.number}`}</span>
				<span class={cx(s.ciDot, s[`ci_${props.pr.ci}`])} title="CI" />
				<span class={s.age}>{age(props.pr.updatedAt || null)}</span>
			</span>
		</Show>
	</button>
);

/** A repository with several PRs: its most urgent PR, then what else waits there. */
const PrRepoLine: Component<{ item: Extract<NeedsYouItem, { type: "pr-repo" }>; onOpen: (pr: PrInput) => void }> = (
	props,
) => (
	<button
		type="button"
		data-control-layout="row"
		class={cx(s.row, s.flat)}
		data-testid="agents-pr-repo"
		onClick={() => props.onOpen(props.item.top)}
	>
		<span class={s.line1}>
			<Glyph kind="pr" />
			<span class={s.name}>{props.item.top.title}</span>
			<span class={cx(s.pill, s[`reason_${props.item.top.reason}`])}>{PR_REASON_LABEL[props.item.top.reason]()}</span>
		</span>
		<span class={s.line2}>
			<span class={s.where}>
				<strong class={s.repoName}>{props.item.top.repoName}</strong>
				{` #${props.item.top.number} · +${props.item.others}`}
			</span>
			<span class={s.reasonChips}>
				<For each={props.item.reasons}>
					{(entry) => (
						<span class={cx(s.reasonChip, s[`chip_${entry.reason}`])} title={PR_REASON_LABEL[entry.reason]()}>
							<span class={s.chipDot} />
							{entry.count}
						</span>
					)}
				</For>
			</span>
			<span class={s.age}>{age(props.item.oldestAt)}</span>
		</span>
	</button>
);

const AgentRowView: Component<{ row: AgentRow; onOpenPr: (pr: PrInput) => void; icon?: "agent" | "report" }> = (
	props,
) => {
	const agent = () => props.row.agent;
	const repoColor = () => {
		const path = agent().repoPath;
		return path ? getRepoTextColor(path) : undefined;
	};
	const hasWorkers = () => props.row.children.length > 0;
	const groupCollapsed = () => hasWorkers() && agentsSection.isGroupCollapsed(agent().id);
	const workerCounts = () => {
		const kids = props.row.children;
		return {
			blocked: kids.filter((kid) => kid.state === "blocked" || kid.state === "stalled").length,
			working: kids.filter((kid) => kid.state === "working").length,
		};
	};
	const leavesIn = () => {
		const at = agent().deliveredAt;
		if (props.row.state !== "delivered" || at === null) return null;
		const minutes = Math.max(1, Math.ceil((at + DELIVERED_TTL_MS - agentsSection.now()) / 60_000));
		return t("agentsSection.leavesIn", "leaves in {minutes}m", { minutes: String(minutes) });
	};
	return (
		<div class={cx(s.agent, props.row.state === "delivered" && s.faded)} data-testid="agents-agent">
			<div class={s.agentHead}>
				<Show when={hasWorkers()} fallback={<span class={s.chevronSpace} />}>
					<button
						type="button"
						class={cx(s.chevron, !groupCollapsed() && s.chevronOpen)}
						aria-expanded={!groupCollapsed()}
						aria-label={t("agentsSection.toggleGroup", "Show or hide workers")}
						onClick={() => agentsSection.toggleGroup(agent().id)}
					>
						<svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
							<path d="M6 4l4 4-4 4z" />
						</svg>
					</button>
				</Show>
				<button
					type="button"
					data-control-layout="row"
					class={cx(s.row, terminalsStore.state.activeId === agent().id && s.selected)}
					data-agent-id={agent().id}
					onClick={() => navigateToTerminal(agent().id)}
				>
					<span class={s.line1}>
						<Show when={props.icon} fallback={<span class={cx(s.dot, s[props.row.state])} />}>
							{(icon) => <Glyph kind={icon()} />}
						</Show>
						<span class={s.name}>{agent().name}</span>
						<Show when={props.row.parentName}>{(parent) => <span class={s.parentHint}>{`${parent()} ›`}</span>}</Show>
						<Show when={agent().unseen && props.icon !== "report"}>
							<span class={s.unread} title={t("agentsSection.unread", "Unread report")}>
								<span class={s.unreadLong}>{t("agentsSection.unreadBadge", "unread")}</span>
								<span class={s.unreadShort}>{t("agentsSection.unreadBadgeShort", "UR")}</span>
							</span>
						</Show>
						<Show when={hasWorkers()}>
							<span class={s.coord}>{t("agentsSection.coord", "COORD")}</span>
						</Show>
						<Show when={props.row.waitingWorkers > 0}>
							<span class={s.needsHint}>
								{t("agentsSection.inNeedsYou", "{count} in Needs you ↑", {
									count: String(props.row.waitingWorkers),
								})}
							</span>
						</Show>
						<Show when={groupCollapsed()}>
							<span class={s.workers}>
								{props.row.children.length === 1
									? t("agentsSection.worker", "1 worker")
									: t("agentsSection.workers", "{count} workers", { count: String(props.row.children.length) })}
								<Show when={workerCounts().blocked}>
									{" · "}
									<span class={cx(s.dot, s.blocked)} />
									{t("agentsSection.workersBlocked", "{count} blocked", { count: String(workerCounts().blocked) })}
								</Show>
								<Show when={workerCounts().working}>
									{" · "}
									<span class={cx(s.dot, s.working)} />
									{t("agentsSection.workersWorking", "{count} working", { count: String(workerCounts().working) })}
								</Show>
							</span>
						</Show>
						<Show when={props.icon && props.row.state !== "blocked"} fallback={<Pill state={props.row.state} />}>
							<span
								class={cx(s.pill, props.icon === "report" ? s.report : s.waiting)}
								title={
									props.icon === "report" ? "An unread agent report is ready to review." : STATE_DESCRIPTION.waiting
								}
							>
								{props.icon === "report"
									? t("agentsSection.reason.report", "unread report")
									: t("agentsSection.reason.question", "question")}
							</span>
						</Show>
					</span>
					<span class={s.line2}>
						<span class={s.where}>
							<span style={repoColor() ? { color: repoColor() } : undefined}>{agent().repoName}</span>
							{agent().repoName && agent().branch ? " · " : ""}
							{agent().branch}
						</span>
					</span>
					<span class={s.line3}>
						<span class={cx(s.intent, props.icon && s.plain)}>{leavesIn() ?? agent().intent ?? ""}</span>
						<span class={s.age}>{age(agent().lastActivityAt)}</span>
					</span>
				</button>
			</div>
			<For each={props.row.prs}>{(pr) => <PrLine pr={pr} nested onOpen={props.onOpenPr} />}</For>
			<Show when={hasWorkers() && !groupCollapsed()}>
				<div class={s.workersList}>
					<For each={props.row.children}>{(child) => <AgentRowView row={child} onOpenPr={props.onOpenPr} />}</For>
				</div>
			</Show>
		</div>
	);
};

const BOT_STATUS: Record<BotSidebarRow["status"], () => string> = {
	idle: STATE_LABEL.idle,
	working: STATE_LABEL.working,
	waiting: STATE_LABEL.waiting,
	paused: () => t("agentsSection.bot.paused", "paused"),
	error: () => t("agentsSection.bot.error", "error"),
};

/** The empty Bots block offers setup instead of disappearing. */
const BotSetupRow: Component = () => (
	<div class={s.agent}>
		<button
			type="button"
			data-control-layout="row"
			class={cx(s.row, s.flat)}
			data-testid="agents-bot-setup"
			onClick={() => botsUi.create()}
		>
			<span class={s.line1}>
				<Glyph kind="bot" />
				<span class={s.name}>{t("bots.setUp", "Set up a bot")}</span>
			</span>
			<span class={s.line2}>
				<span class={s.where}>{t("bots.setUpDetail", "Orchestrator or Architect conversation")}</span>
			</span>
		</button>
	</div>
);

const BotRowView: Component<{ bot: BotSidebarRow; quickSwitcherActive?: boolean }> = (props) => {
	const selected = () => botsUi.selectedId() === props.bot.id;
	return (
		<div class={s.bot} data-testid="agents-bot" data-bot-id={props.bot.id}>
			<button
				type="button"
				data-control-layout="row"
				class={cx(s.botMain, selected() && s.selected)}
				data-testid="agents-bot-row"
				onClick={() => {
					botsUi.select(props.bot.id);
					mdTabsStore.addBot(props.bot.id, props.bot.name);
				}}
			>
				<Glyph kind="bot" />
				<span class={s.botName} title={props.bot.name}>
					{props.bot.name}
				</span>
				<Show when={!selected() && props.bot.children.length > 0}>
					<span class={s.workers}>
						{props.bot.children.length === 1
							? t("agentsSection.worker", "1 worker")
							: t("agentsSection.workers", "{count} workers", { count: String(props.bot.children.length) })}
					</span>
				</Show>
				<span class={cx(s.pill, props.bot.status === "error" ? s.blocked : s[props.bot.status])}>
					{BOT_STATUS[props.bot.status]()}
				</span>
				<Show when={props.quickSwitcherActive}>
					<span class={cx(sidebarStyles.branchShortcut, s.botShortcut)} data-hint="" data-testid="bot-shortcut-badge">
						{keyFor(`switch-branch-${props.bot.shortcutIndex}`)}
					</span>
				</Show>
				<Show when={props.bot.needsYou > 0}>
					<span class={s.needsHint} title={t("agentsSection.needsYou", "Needs you")}>
						{props.bot.needsYou} ↑
					</span>
				</Show>
			</button>
			<Show when={(props.bot.status === "working" || props.bot.status === "error") && props.bot.detail}>
				<div class={s.botDetail}>{props.bot.detail}</div>
			</Show>
			<Show when={selected() && props.bot.children.length > 0}>
				<div class={s.botChildren} data-testid="agents-bot-children">
					<For each={props.bot.children}>
						{(child) => (
							<div class={s.botChild} data-testid="agents-bot-child">
								<Glyph kind={child.reference?.source ?? "agent"} />
								<span class={s.workItem}>
									{child.reference?.id ?? t("agentsSection.bot.unassigned", "No work item")}
								</span>
								<span class={s.botName} title={child.name}>
									{child.name}
								</span>
								<span
									class={cx(s.dot, child.status === "error" ? s.blocked : s[child.status])}
									title={BOT_STATUS[child.status]()}
								/>
							</div>
						)}
					</For>
				</div>
			</Show>
		</div>
	);
};

function openWaiting(item: WaitingInput): void {
	const source = waitingItemsStore.snapshot()?.items.find((entry) => entry.id === item.id);
	if (source?.target?.type === "workflow") {
		workflowsUi.openRun(source.project, source.target.runId);
		return;
	}
	if (source?.target?.type === "acp") {
		aiChatRequestNavigation.open(source.target.sessionId, source.target.requestId);
		return;
	}
	if (isFabbricaId(item.id)) {
		openFabbricaConsole();
		return;
	}
	if (source) revealWaitingItem(source);
}

const WaitingRow: Component<{ item: WaitingInput }> = (props) => {
	const source = () => waitingItemsStore.snapshot()?.items.find((entry) => entry.id === props.item.id);
	return (
		<div class={s.agent}>
			<button
				type="button"
				data-control-layout="row"
				class={cx(s.row, s.flat)}
				data-testid="agents-waiting-row"
				onClick={() => openWaiting(props.item)}
			>
				<span class={s.line1}>
					<Glyph kind={props.item.kind} />
					<span class={s.name}>{props.item.title}</span>
					<span class={cx(s.pill, s.waiting)}>{WAITING_LABEL[props.item.kind]()}</span>
				</span>
				<span class={s.line2}>
					<span class={s.where}>{props.item.detail}</span>
				</span>
			</button>
			<Show when={source()}>
				{(item) => (
					<>
						<NativeAttentionActions item={item()} class={s.nativeAnswer} />
						<TriggerAttentionActions item={item()} class={s.questionAnswer} />
						<QuestionTicketActions item={item()} class={s.questionAnswer} />
						<Show when={item().kind === "outside_request"}>
							<OutsideRequestActions item={item()} class={s.answer} />
						</Show>
					</>
				)}
			</Show>
		</div>
	);
};

/** Sources that could not be read: their items are absent, not resolved. */
function notices(): string[] {
	const snapshot = waitingItemsStore.snapshot();
	const out = [...(snapshot?.warnings ?? [])];
	if (waitingItemsStore.failed()) out.push(t("agentsSection.waitingFailed", "Waiting items are unavailable."));
	const fabbrica = snapshot?.fabbrica;
	if (fabbrica?.state === "unknown") out.push(`Fabbrica state is unknown: ${fabbrica.reason ?? "the read failed"}`);
	if (fabbrica?.state === "connect") out.push("Connect Fabbrica: authorize the fabbrica server in Settings › MCP.");
	return out;
}

const Count: Component<{ cls: string; value: number; label: string }> = (props) => (
	<Show when={props.value > 0}>
		<span class={s.count} title={props.label}>
			<span class={cx(s.dot, props.cls)} />
			{props.value}
		</span>
	</Show>
);

/**
 * A block heading that folds its block. Folded, it keeps a one-line summary so nothing
 * urgent is hidden silently. The fold lives in sessionStorage with the coordinator groups.
 */
const AgentBlock: Component<{
	block: "bots" | "active" | "delivered";
	children: JSX.Element;
	label: string;
	count: number;
	summary: JSX.Element;
	class?: string;
}> = (props) => {
	const folded = () => agentsSection.isGroupCollapsed(`block:${props.block}`);
	const contentId = createUniqueId();
	return (
		<>
			<button
				type="button"
				data-control-layout="row"
				class={cx(s.blockLabel, props.class)}
				aria-expanded={!folded()}
				aria-controls={contentId}
				data-testid={`agents-block-${props.block}`}
				title={
					{
						bots: "Long-lived bots and their current workers.",
						active: "Agents that are working or idle and ready for another prompt.",
						delivered:
							"Finished while not viewed. Read results stay here briefly, then leave this list; the terminal stays open.",
					}[props.block]
				}
				onClick={() => agentsSection.toggleGroup(`block:${props.block}`)}
			>
				<svg
					class={cx(s.blockChevron, !folded() && s.chevronOpen)}
					viewBox="0 0 16 16"
					fill="currentColor"
					aria-hidden="true"
				>
					<path d="M6 4l4 4-4 4z" />
				</svg>
				{props.label}
				<span class={s.blockCount}>{props.count}</span>
				<Show when={folded()}>
					<span class={s.blockSummary}>{props.summary}</span>
				</Show>
			</button>
			<div class={s.blockRows} id={contentId} hidden={folded()}>
				{props.children}
			</div>
		</>
	);
};

/** One summary chip: an icon or a state dot, then its count. Absent when the count is zero. */
const SummaryChip: Component<{
	value: number;
	label: string;
	glyph?: keyof typeof ICON;
	dot?: string;
	strong?: boolean;
}> = (props) => (
	<Show when={props.value > 0}>
		<span class={cx(s.summaryChip, props.strong && s.summaryStrong)} title={props.label}>
			<Show when={props.glyph} fallback={<span class={cx(s.dot, props.dot)} />}>
				{(glyph) => <Glyph kind={glyph()} />}
			</Show>
			{props.value}
		</span>
	</Show>
);

/**
 * Pinned AGENTS section above the repositories (story 3352-3232): every repository's
 * agents in Needs you, Bots, Agents and Delivered blocks. Needs you never scrolls; the other blocks scroll under
 * the height cap. State is the backend `activity` value, rendered only.
 */
export const AgentsSection: Component<{
	quickSwitcherActive?: boolean;
	onShowPrDetail: (repoPath: string, branch: string) => void;
}> = (props) => {
	onCleanup(waitingItemsStore.retain({ health: true }));
	onMount(() => onCleanup(inboxStore.retain()));
	let root: HTMLElement | undefined;
	let scroller: HTMLDivElement | undefined;
	createEffect(
		on(agentsSection.revealTick, () => requestAnimationFrame(() => root?.scrollIntoView({ block: "nearest" })), {
			defer: true,
		}),
	);
	const bots = () => waitingItemsStore.snapshot()?.bots ?? [];
	const overview = () => agentsSection.overview();
	const counts = () => overview().counts;
	const waitingCount = () => counts().needsYou;
	// The repository's GitHub panel, next to the sidebar; the popover only when the panel cannot list it.
	const openPr = (pr: PrInput) => {
		if (!githubPanelOpeners.open(pr.repoPath, pr.branch)) props.onShowPrDetail(pr.repoPath, pr.branch);
	};

	let needsList: HTMLDivElement | undefined;
	let stopResize: (() => void) | undefined;
	onCleanup(() => stopResize?.());
	const [dragging, setDragging] = createSignal<"needs" | "agents" | null>(null);

	// Both lines are handles: each sets the height of the list right above it.
	const startResize = (
		handle: "needs" | "agents",
		target: HTMLElement | undefined,
		setHeight: (value: number) => void,
		event: MouseEvent,
	) => {
		event.preventDefault();
		const sidebar = root?.parentElement;
		if (!target || !sidebar) return;
		stopResize?.();
		const startY = event.clientY;
		const startHeight = target.getBoundingClientRect().height;
		const max = sidebar.clientHeight * 0.7;
		const move = (e: MouseEvent) => setHeight(Math.min(max, Math.max(60, startHeight + e.clientY - startY)));
		const up = () => {
			document.removeEventListener("mousemove", move);
			document.removeEventListener("mouseup", up);
			setDragging(null);
			stopResize = undefined;
		};
		stopResize = up;
		setDragging(handle);
		document.addEventListener("mousemove", move);
		document.addEventListener("mouseup", up);
	};
	const divider = (handle: "needs" | "agents", testId: string, onDown: (e: MouseEvent) => void, reset: () => void) => (
		<div
			class={cx(s.divider, dragging() === handle && s.dragging)}
			data-testid={testId}
			onMouseDown={onDown}
			onDblClick={reset}
		/>
	);

	const summary = () => (
		<span class={s.summary}>
			<Count cls={s.waiting} value={waitingCount()} label={t("agentsSection.needsYou", "Needs you")} />
			<Show when={waitingCount()}>
				<span class={s.summaryText}>{t("agentsSection.needYou", "need you")}</span>
			</Show>
			<Count cls={s.working} value={counts().working} label={t("agentsSection.state.working", "working")} />
			<Show when={counts().working}>
				<span class={s.summaryText}>{t("agentsSection.state.working", "working")}</span>
			</Show>
			<Count cls={s.blocked} value={counts().blocked} label={t("agentsSection.state.blocked", "blocked")} />
			<Show when={counts().blocked}>
				<span class={s.summaryText}>{t("agentsSection.state.blocked", "blocked")}</span>
			</Show>
			<Show when={counts().prs}>
				<span class={s.summaryText}>{t("agentsSection.prs", "{count} PRs", { count: String(counts().prs) })}</span>
			</Show>
		</span>
	);

	// Always shown: the Bots block is the persistent entry for setting up a bot.
	return (
		<>
			<section
				ref={root}
				class={s.section}
				data-testid="agents-section"
				data-collapsed={agentsSection.collapsed() ? "" : undefined}
				aria-label={t("agentsSection.title", "Agents")}
			>
				<button
					type="button"
					class={s.header}
					data-control-layout="row"
					data-testid="agents-section-toggle"
					aria-expanded={!agentsSection.collapsed()}
					onClick={() => agentsSection.setCollapsed(!agentsSection.collapsed())}
				>
					<svg
						class={cx(s.headerChevron, !agentsSection.collapsed() && s.chevronOpen)}
						viewBox="0 0 16 16"
						fill="currentColor"
						aria-hidden="true"
					>
						<path d="M6 4l4 4-4 4z" />
					</svg>
					<Show when={!agentsSection.collapsed()} fallback={summary()}>
						<span class={s.title}>{t("agentsSection.heading", "Needs you & agents")}</span>
						<span class={s.rule} aria-hidden="true" />
						<span class={s.counts}>
							<Count cls={s.waiting} value={waitingCount()} label={t("agentsSection.needsYou", "Needs you")} />
							<Count cls={s.blocked} value={counts().blocked} label={t("agentsSection.state.blocked", "blocked")} />
							<Count cls={s.working} value={counts().working} label={t("agentsSection.state.working", "working")} />
							<span class={s.total}>{`· ${counts().total + bots().length}`}</span>
						</span>
						<svg class={s.pin} viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
							<path d="M10 1l5 5-1 1-1-1-3 3 .5 3.5-1 1L6 10l-4 4-.7-.7 4-4L2 6l1-1 3.5.5 3-3-1-1z" />
						</svg>
					</Show>
				</button>
				<button
					type="button"
					data-control-layout="row"
					class={cx(s.inboxEntry, uiStore.state.inboxPanelVisible && s.inboxEntryOpen)}
					data-testid="agents-inbox-entry"
					aria-expanded={uiStore.state.inboxPanelVisible}
					title={t("inbox.open", "Open the Inbox")}
					onClick={() => uiStore.setInboxPanelVisible(!uiStore.state.inboxPanelVisible)}
				>
					<Glyph kind="request" />
					<span class={s.inboxLabel}>{t("agentsSection.needsYou", "Needs you")}</span>
					<Show when={inboxStore.unreadCount() > 0}>
						<span class={s.inboxUnread}>
							<span class={s.inboxUnreadDot} aria-hidden="true" />
							{t("inbox.unreadCount", "{count} unread", { count: String(inboxStore.unreadCount()) })}
						</span>
					</Show>
					<span class={s.inboxCount}>{inboxStore.answerCount()}</span>
				</button>
				<Show when={!agentsSection.collapsed()}>
					<div
						ref={needsList}
						class={s.needsYou}
						data-testid="agents-needs-you"
						style={
							agentsSection.needsHeight() !== null ? { "max-height": `${agentsSection.needsHeight()}px` } : undefined
						}
					>
						<Show when={waitingCount() > 0}>
							<For each={overview().needsYou}>
								{(item: NeedsYouItem) => {
									switch (item.type) {
										case "agent":
											return <AgentRowView row={item.row} onOpenPr={openPr} icon="agent" />;
										case "report":
											return <AgentRowView row={item.row} onOpenPr={openPr} icon="report" />;
										case "waiting":
											return <WaitingRow item={item.item} />;
										case "pr":
											return <PrLine pr={item.pr} onOpen={openPr} />;
										case "pr-repo":
											return <PrRepoLine item={item} onOpen={openPr} />;
									}
								}}
							</For>
						</Show>
						<For each={notices()}>{(notice) => <p class={s.notice}>{notice}</p>}</For>
					</div>
					<Show when={waitingCount() > 0 || notices().length > 0}>
						{divider(
							"needs",
							"agents-needs-you-divider",
							(e) => startResize("needs", needsList, agentsSection.setNeedsHeight, e),
							() => agentsSection.setNeedsHeight(null),
						)}
					</Show>
					<div
						ref={scroller}
						class={s.scroll}
						data-testid="agents-active"
						style={agentsSection.height() !== null ? { "max-height": `${agentsSection.height()}px` } : undefined}
					>
						<Show when={(waitingItemsStore.snapshot()?.resolved?.length ?? 0) > 0}>
							<details>
								<summary class={s.blockHeading}>
									{t("bots.answeredQuestions", "Answered questions")}
									<span class={s.blockCount}>{waitingItemsStore.snapshot()?.resolved?.length ?? 0}</span>
								</summary>
								<ResolvedBotQuestions items={waitingItemsStore.snapshot()?.resolved ?? []} class={s.questionAnswer} />
							</details>
						</Show>
						<AgentBlock block="bots" count={bots().length} label={t("agentsSection.bots", "Bots")} summary={null}>
							<For each={bots()} fallback={<BotSetupRow />}>
								{(bot) => <BotRowView bot={bot} quickSwitcherActive={props.quickSwitcherActive} />}
							</For>
						</AgentBlock>
						<Show when={overview().active.length > 0}>
							<AgentBlock
								block="active"
								count={counts().active}
								label={t("agentsSection.agents", "Agents")}
								summary={
									<>
										<SummaryChip
											value={counts().activeStates.blocked}
											dot={s.blocked}
											strong
											label={t("agentsSection.state.blocked", "blocked")}
										/>
										<SummaryChip
											value={counts().activeStates.working}
											dot={s.working}
											label={t("agentsSection.state.working", "working")}
										/>
										<SummaryChip
											value={counts().activeStates.idle}
											dot={s.idle}
											label={t("agentsSection.state.idle", "idle")}
										/>
									</>
								}
							>
								<For each={overview().active}>{(row) => <AgentRowView row={row} onOpenPr={openPr} />}</For>
							</AgentBlock>
						</Show>
						<Show when={overview().delivered.length > 0}>
							<AgentBlock
								block="delivered"
								count={overview().delivered.length}
								label={t("agentsSection.delivered", "Delivered")}
								summary={null}
							>
								<For each={overview().delivered}>{(row) => <AgentRowView row={row} onOpenPr={openPr} />}</For>
							</AgentBlock>
						</Show>
					</div>
				</Show>
			</section>
			<Show when={!agentsSection.collapsed()}>
				{divider(
					"agents",
					"agents-section-divider",
					(e) => startResize("agents", scroller, agentsSection.setHeight, e),
					() => agentsSection.setHeight(null),
				)}
			</Show>
		</>
	);
};
