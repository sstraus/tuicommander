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
import { botsUi } from "../../stores/botsUi";
import { githubPanelOpeners } from "../../stores/githubPanelOpeners";
import { inboxStore } from "../../stores/inbox";
import { inboxTab, openInboxTab } from "../../stores/inboxTab";
import { mdTabsStore } from "../../stores/mdTabs";
import { uiStore } from "../../stores/ui";
import { type BotSidebarRow, isFabbricaId, openFabbricaConsole, waitingItemsStore } from "../../stores/waitingItems";
import { cx } from "../../utils";
import { keyFor } from "../../utils/hotkey";
import { getRepoTextColor } from "../../utils/repoColor";
import { waitingLabel } from "../InboxPanel/labels";
import { NativeAttentionActions } from "../shared/NativeAttentionActions";
import { OutsideRequestActions } from "../shared/OutsideRequestActions";
import { QuestionTicketActions, ResolvedBotQuestions } from "../shared/QuestionTicketActions";
import { isDismissible, TriggerAttentionActions } from "../shared/TriggerAttentionActions";
import { Button } from "../ui/Button";
import { ChevronIcon } from "../ui/ChevronIcon";
import { AgentRowView, age, Glyph, type ICON, PR_REASON_LABEL, PrLine, STATE_LABEL } from "./AgentRowView";
import s from "./AgentsSection.module.css";
import type { NeedsYouItem, PrInput, WaitingInput } from "./agentsOverview";
import sidebarStyles from "./Sidebar.module.css";

/** Failures use the error colour, as in the Inbox. */
const FAILED_WAITING: ReadonlySet<WaitingInput["kind"]> = new Set([
	"trigger",
	"run-failed",
	"run-timed-out",
	"lost-worker",
]);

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

export const BOT_STATUS: Record<BotSidebarRow["status"], () => string> = {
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
	const selected = () => {
		const tab = mdTabsStore.getActive();
		return tab?.type === "bot" && tab.botId === props.bot.id;
	};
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
	if (isFabbricaId(item.id)) {
		openFabbricaConsole();
		return;
	}
	if (source) revealWaitingItem(source);
}

const WaitingRow: Component<{ item: WaitingInput }> = (props) => {
	const source = () => waitingItemsStore.snapshot()?.items.find((entry) => entry.id === props.item.id);
	const dismissible = () => {
		const item = source();
		return item !== undefined && isDismissible(item);
	};
	return (
		<div class={s.agent} data-dismiss-row={dismissible() ? "" : undefined}>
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
					<Show when={source()}>
						{(item) => (
							<span class={cx(s.pill, FAILED_WAITING.has(props.item.kind) ? s.blocked : s.waiting)}>
								{item().notInstalled
									? t("agentsSection.waiting.notInstalled", "not installed")
									: waitingLabel(item().kind)}
							</span>
						)}
					</Show>
				</span>
				<Show when={source()?.target?.type !== "question"}>
					<span class={s.line2}>
						<span
							class={s.where}
							style={
								props.item.kind === "manual-check" && props.item.repoPath
									? { color: getRepoTextColor(props.item.repoPath) }
									: undefined
							}
						>
							{props.item.kind === "manual-check" ? props.item.repoName : props.item.detail}
						</span>
					</span>
				</Show>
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
export const AgentBlock: Component<{
	block: "needs" | "answered" | "bots" | "active" | "delivered" | "terminals";
	/** The Agents tab folds its blocks apart from the sidebar. */
	tree?: boolean;
	children: JSX.Element;
	label: string;
	count: number;
	summary: JSX.Element;
	class?: string;
	/** The saved toggle then means open. */
	startsFolded?: boolean;
}> = (props) => {
	const groupId = () => `${props.tree ? "tree:" : ""}block:${props.block}`;
	const folded = () => agentsSection.isGroupCollapsed(groupId()) !== !!props.startsFolded;
	const contentId = createUniqueId();
	return (
		<>
			<button
				type="button"
				data-control-layout="row"
				class={cx(s.blockLabel, props.class)}
				aria-expanded={!folded()}
				aria-controls={contentId}
				data-testid={`agents-${props.tree ? "tree-" : ""}block-${props.block}`}
				title={
					{
						needs: "What waits for you. Folded, the count stays in the header.",
						answered: "Bot questions that have an answer.",
						bots: "Long-lived bots and their current workers.",
						active: "Agents that are working or idle and ready for another prompt.",
						delivered:
							"Finished while not viewed. Read results stay here briefly, then leave this list; the terminal stays open.",
						terminals: "Terminals without an agent.",
					}[props.block]
				}
				onClick={() => agentsSection.toggleGroup(groupId())}
			>
				<span class={cx(s.blockChevron, !folded() && s.chevronOpen)}>
					<ChevronIcon />
				</span>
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
	const waitingCount = () => inboxStore.needsYouCount();
	const inboxShown = () => uiStore.state.inboxPanelVisible && inboxTab() === "inbox";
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
				<div class={s.header}>
					<button
						type="button"
						class={s.headerToggle}
						data-control-layout="row"
						data-testid="agents-section-toggle"
						aria-expanded={!agentsSection.collapsed()}
						onClick={() => agentsSection.setCollapsed(!agentsSection.collapsed())}
					>
						<span class={cx(s.headerChevron, !agentsSection.collapsed() && s.chevronOpen)}>
							<ChevronIcon />
						</span>
						<span class={s.title}>{t("agentsSection.heading", "Needs you & agents")}</span>
						<Show when={!agentsSection.collapsed()} fallback={summary()}>
							<span class={s.rule} aria-hidden="true" />
						</Show>
					</button>
					<Button
						variant="ghost"
						size="compact"
						class={cx(s.inboxEntry, inboxShown() && s.inboxEntryOpen, waitingCount() > 0 && s.inboxAttention)}
						data-testid="agents-inbox-entry"
						aria-label={t("inbox.open", "Open the Inbox")}
						aria-expanded={inboxShown()}
						title={t("agentsSection.needsYou", "Needs you")}
						onClick={() => openInboxTab("inbox", true)}
					>
						<Glyph kind="request" />
						{waitingCount()}
					</Button>
					<Show when={!agentsSection.collapsed()}>
						<span class={s.counts}>
							<Count cls={s.blocked} value={counts().blocked} label={t("agentsSection.state.blocked", "blocked")} />
							<Count cls={s.working} value={counts().working} label={t("agentsSection.state.working", "working")} />
							<span class={s.total}>{`· ${counts().total + bots().length}`}</span>
						</span>
					</Show>
					<Show when={notices().length > 0}>
						<span class={s.warning} role="img" title={notices().join("\n")} aria-label={notices().join("\n")}>
							<svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
								<path d="M8 1 16 15H0L8 1Zm-.75 4v5h1.5V5h-1.5Zm0 6v1.5h1.5V11h-1.5Z" />
							</svg>
						</span>
					</Show>
				</div>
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
							<AgentBlock
								block="needs"
								count={overview().needsYou.length}
								label={t("agentsSection.needsYou", "Needs you")}
								summary={null}
							>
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
							</AgentBlock>
						</Show>
					</div>
					<Show when={(waitingCount() > 0 && !agentsSection.isGroupCollapsed("block:needs")) || notices().length > 0}>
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
							<AgentBlock
								block="answered"
								startsFolded
								count={waitingItemsStore.snapshot()?.resolved?.length ?? 0}
								label={t("bots.answeredQuestions", "Answered questions")}
								summary={null}
							>
								<ResolvedBotQuestions items={waitingItemsStore.snapshot()?.resolved ?? []} class={s.answered} />
							</AgentBlock>
						</Show>
						<Show when={waitingItemsStore.snapshot()}>
							<AgentBlock block="bots" count={bots().length} label={t("agentsSection.bots", "Bots")} summary={null}>
								<For each={bots()} fallback={<BotSetupRow />}>
									{(bot) => <BotRowView bot={bot} quickSwitcherActive={props.quickSwitcherActive} />}
								</For>
							</AgentBlock>
						</Show>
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
