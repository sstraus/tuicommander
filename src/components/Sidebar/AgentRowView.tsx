import { type Component, For, Show } from "solid-js";
import { t } from "../../i18n";
import { agentsSection } from "../../stores/agentsSection";
import { terminalsStore } from "../../stores/terminals";
import { cx } from "../../utils";
import { navigateToTerminal } from "../../utils/navigateToTerminal";
import { getRepoTextColor } from "../../utils/repoColor";
import { waitingAge } from "../../utils/waitingAge";
import { GlobeIcon } from "../GlobeIcon";
import { Button } from "../ui/Button";
import { ChevronIcon } from "../ui/ChevronIcon";
import s from "./AgentsSection.module.css";
import {
	type AgentDetails,
	type AgentRow,
	type AgentRowState,
	DELIVERED_TTL_MS,
	type PrInput,
	type PrReason,
	type WaitingInput,
} from "./agentsOverview";

export const STATE_LABEL: Record<AgentRowState, () => string> = {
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

export const PR_REASON_LABEL: Record<PrReason, () => string> = {
	"review-required": () => t("agentsSection.pr.review", "review requested"),
	"changes-requested": () => t("agentsSection.pr.changes", "changes requested"),
	"ci-failed": () => t("agentsSection.pr.ciFailed", "CI failed"),
	conflict: () => t("agentsSection.pr.conflict", "conflict"),
	ready: () => t("agentsSection.pr.ready", "ready to merge"),
	external: () => t("agentsSection.pr.external", "external PR needs triage"),
};

/** Monochrome glyphs, one per Needs-you kind. */
export const ICON: Record<
	"agent" | "report" | "pr" | "story" | "plan" | "issue" | "request" | WaitingInput["kind"],
	string
> = {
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
	"run-failed": "M7 2h2v7H7zm0 9h2v2H7z",
	"run-timed-out": "M7 2h2v7H7zm0 9h2v2H7z",
	"lost-worker": "M7 2h2v7H7zm0 9h2v2H7z",
	question: "M2 3h12v8H6l-3 3v-3H2z",
	"outside-request": "M2 3h12v8H6l-3 3v-3H2z",
};

export const Glyph: Component<{ kind: keyof typeof ICON }> = (props) => (
	<svg class={s.glyph} viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
		<path d={ICON[props.kind]} />
	</svg>
);

export const age = (since: number | null) => (since ? waitingAge(since, agentsSection.now()) : "");

const Pill: Component<{ state: AgentRowState }> = (props) => (
	<span class={cx(s.pill, s[props.state])} title={STATE_DESCRIPTION[props.state]}>
		{STATE_LABEL[props.state]()}
	</span>
);

export const PrLine: Component<{ pr: PrInput; onOpen: (pr: PrInput) => void; nested?: boolean }> = (props) => (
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

/** The Agents tab around its rows. The detached window has no terminals, so it supplies each answer itself. */
export interface AgentTreeHost {
	activeId: () => string | null;
	open: (id: string) => void;
	/** Undefined: the colour is not known here. */
	repoColor: (repoPath: string) => string | undefined;
	isPromoted: (id: string) => boolean;
	togglePromote: (id: string) => void;
}

const oneLineOf = (text: string) => text.replace(/\s+/g, " ").trim();

/** Lines that only the Agents tab shows: the work in progress and the last error. */
const DetailLines: Component<{ details: AgentDetails }> = (props) => (
	<>
		<Show when={props.details.task}>
			{(task) => (
				<span class={s.line3}>
					<TaskGlyph />
					<span class={s.where} title={task()}>
						{oneLineOf(task())}
					</span>
				</span>
			)}
		</Show>
		<Show when={props.details.subTasks > 0}>
			<span class={s.line3}>
				<TaskGlyph />
				<span class={s.where}>
					{props.details.subTasks === 1
						? t("agentsSection.subTask", "1 sub-task running")
						: t("agentsSection.subTasks", "{count} sub-tasks running", { count: String(props.details.subTasks) })}
				</span>
			</span>
		</Show>
		<Show when={props.details.lastError}>
			{(error) => (
				<span class={cx(s.line3, s.lastError)}>
					<span class={s.where} title={error()}>
						{oneLineOf(error())}
					</span>
				</span>
			)}
		</Show>
	</>
);

const TaskGlyph: Component = () => (
	<svg class={s.taskGlyph} viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
		<path d="M2 3h12v1.4H2zm0 4.3h12v1.4H2zm0 4.3h8V13H2z" />
	</svg>
);

/**
 * One agent, with its workers. `tree` makes it a row of the Agents tab, which adds details;
 * without it, it is the sidebar row.
 */
export const AgentRowView: Component<{
	row: AgentRow;
	onOpenPr?: (pr: PrInput) => void;
	icon?: "agent" | "report";
	tree?: AgentTreeHost;
	/** Under a coordinator or a bot. */
	nested?: boolean;
}> = (props) => {
	const agent = () => props.row.agent;
	const repoColor = () => {
		const path = agent().repoPath;
		return path ? (props.tree ? props.tree.repoColor(path) : getRepoTextColor(path)) : undefined;
	};
	const details = () => (props.tree ? agent().details : undefined);
	const isShell = () => details()?.agentType === "shell";
	// The two views fold their groups independently.
	const groupId = () => (props.tree ? `tree:${agent().id}` : agent().id);
	const activeId = () => (props.tree ? props.tree.activeId() : terminalsStore.state.activeId);
	const hasWorkers = () => props.row.children.length > 0;
	const groupCollapsed = () => hasWorkers() && agentsSection.isGroupCollapsed(groupId());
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
	const repo = () => agent().repoName ?? details()?.folder ?? null;
	const place = () => [repo(), agent().branch, details()?.agentType].filter(Boolean).join(" · ");
	const where = () => (
		<span class={s.where} data-tooltip={place()} data-tooltip-pos="bottom">
			<span style={repoColor() ? { color: repoColor() } : undefined}>{repo()}</span>
			{repo() && agent().branch ? " · " : ""}
			{agent().branch}
			<Show when={details()}>
				{(shown) => <span class={s.agentType}>{`${repo() || agent().branch ? " · " : ""}${shown().agentType}`}</span>}
			</Show>
		</span>
	);
	const intent = () =>
		// A delivered row leaves the sidebar, not the Agents tab.
		(props.tree ? null : leavesIn()) ?? agent().intent ?? oneLineOf(details()?.lastPrompt ?? "");
	const ageLabel = () => <span class={s.age}>{age(agent().lastActivityAt)}</span>;
	const promoteLabel = () =>
		props.tree?.isPromoted(agent().id)
			? t("agentsSection.demote", "Remove from Global Workspace")
			: t("agentsSection.promote", "Add to Global Workspace");
	// An idle agent has no intent to show, so its place and age fit beside the name.
	const oneLine = () => props.row.state === "idle" && !props.icon && !props.tree;
	return (
		<div
			class={cx(s.agent, props.tree && s.treeAgent, props.row.state === "delivered" && !props.tree && s.faded)}
			data-testid="agents-agent"
		>
			<div class={s.agentHead}>
				<Show when={hasWorkers()} fallback={<span class={s.chevronSpace} />}>
					<button
						type="button"
						class={cx(s.chevron, !groupCollapsed() && s.chevronOpen)}
						aria-expanded={!groupCollapsed()}
						aria-label={t("agentsSection.toggleGroup", "Show or hide workers")}
						onClick={() => agentsSection.toggleGroup(groupId())}
					>
						<ChevronIcon />
					</button>
				</Show>
				<button
					type="button"
					data-control-layout="row"
					class={cx(s.row, activeId() === agent().id && s.selected)}
					data-agent-id={agent().id}
					onClick={() => (props.tree ? props.tree.open(agent().id) : navigateToTerminal(agent().id))}
				>
					<span class={s.line1}>
						<Show
							when={props.icon}
							fallback={
								<span class={cx(s.dot, isShell() && props.row.state === "idle" ? s.shellDot : s[props.row.state])} />
							}
						>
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
						<Show when={groupCollapsed() || (props.tree && hasWorkers())}>
							<span class={s.workers}>
								{props.row.children.length === 1
									? t("agentsSection.worker", "1 worker")
									: t("agentsSection.workers", "{count} workers", { count: String(props.row.children.length) })}
								<Show when={groupCollapsed() && workerCounts().blocked}>
									{" · "}
									<span class={cx(s.dot, s.blocked)} />
									{t("agentsSection.workersBlocked", "{count} blocked", { count: String(workerCounts().blocked) })}
								</Show>
								<Show when={groupCollapsed() && workerCounts().working}>
									{" · "}
									<span class={cx(s.dot, s.working)} />
									{t("agentsSection.workersWorking", "{count} working", { count: String(workerCounts().working) })}
								</Show>
							</span>
						</Show>
						<Show when={oneLine()}>
							{where()}
							{ageLabel()}
						</Show>
						<Show
							when={props.icon && props.row.state !== "blocked"}
							fallback={
								<Show when={!(isShell() && props.row.state === "idle")} fallback={ageLabel()}>
									<Pill state={props.row.state} />
								</Show>
							}
						>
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
					<Show when={!oneLine()}>
						<span class={s.line2}>{where()}</span>
						<Show when={!(isShell() && props.row.state === "idle")}>
							<span class={s.line3}>
								<span class={cx(s.intent, props.icon && s.plain)}>{intent()}</span>
								{ageLabel()}
							</span>
						</Show>
						<Show when={details()}>{(shown) => <DetailLines details={shown()} />}</Show>
					</Show>
				</button>
				<Show when={!props.nested && props.tree}>
					{(tree) => (
						<span class={s.globe}>
							<Button
								variant="ghost"
								shape="icon"
								pressedIndicator="none"
								class={cx(s.promote, tree().isPromoted(agent().id) && s.promoted)}
								aria-pressed={tree().isPromoted(agent().id)}
								aria-label={promoteLabel()}
								title={promoteLabel()}
								onClick={() => tree().togglePromote(agent().id)}
							>
								<GlobeIcon size={11} />
							</Button>
						</span>
					)}
				</Show>
			</div>
			<For each={props.row.prs}>{(pr) => <PrLine pr={pr} nested onOpen={(opened) => props.onOpenPr?.(opened)} />}</For>
			<Show when={hasWorkers() && !groupCollapsed()}>
				<div class={s.workersList}>
					<For each={props.row.children}>
						{(child) => <AgentRowView row={child} onOpenPr={props.onOpenPr} tree={props.tree} nested />}
					</For>
				</div>
			</Show>
		</div>
	);
};
