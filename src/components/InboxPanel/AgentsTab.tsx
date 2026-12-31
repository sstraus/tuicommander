import { type Component, For, onCleanup, onMount, Show } from "solid-js";
import { t } from "../../i18n";
import { agentsSection } from "../../stores/agentsSection";
import { automationsUi } from "../../stores/automations";
import { botsUi } from "../../stores/botsUi";
import { globalWorkspaceStore } from "../../stores/globalWorkspace";
import { mdTabsStore } from "../../stores/mdTabs";
import { terminalsStore } from "../../stores/terminals";
import { type BotSidebarRow, waitingItemsStore } from "../../stores/waitingItems";
import { cx } from "../../utils";
import { navigateToTerminal } from "../../utils/navigateToTerminal";
import { getRepoTextColor } from "../../utils/repoColor";
import { AgentRowView, type AgentTreeHost } from "../Sidebar/AgentRowView";
import { AgentBlock, BOT_STATUS } from "../Sidebar/AgentsSection";
import a from "../Sidebar/AgentsSection.module.css";
import type { AgentRow } from "../Sidebar/agentsOverview";
import { Button } from "../ui/Button";
import { ChevronIcon } from "../ui/ChevronIcon";
import s from "./InboxPanel.module.css";
import { BOT_ICON_PATH } from "./InboxRow";

export interface AgentsTabHost extends AgentTreeHost {
	openBot: (id: string, name: string) => void;
	openRuns: () => void;
}

const mainWindowHost: AgentsTabHost = {
	activeId: () => terminalsStore.state.activeId,
	open: navigateToTerminal,
	repoColor: getRepoTextColor,
	isPromoted: globalWorkspaceStore.isPromoted,
	togglePromote: globalWorkspaceStore.togglePromote,
	openBot: (id, name) => {
		botsUi.select(id);
		mdTabsStore.addBot(id, name);
	},
	openRuns: () => automationsUi.openRuns({ connectionId: undefined }),
};

const BotTreeRow: Component<{ bot: BotSidebarRow; workers: AgentRow[]; host: AgentsTabHost }> = (props) => {
	const groupId = () => `tree:bot:${props.bot.id}`;
	const folded = () => agentsSection.isGroupCollapsed(groupId());
	const count = () => props.workers.length;
	return (
		<div class={a.agent} data-testid="agents-tree-bot">
			<div class={a.agentHead}>
				<Show when={count() > 0} fallback={<span class={a.chevronSpace} />}>
					<button
						type="button"
						class={cx(a.chevron, !folded() && a.chevronOpen)}
						aria-expanded={!folded()}
						aria-label={t("agentsSection.toggleGroup", "Show or hide workers")}
						onClick={() => agentsSection.toggleGroup(groupId())}
					>
						<ChevronIcon />
					</button>
				</Show>
				<button
					type="button"
					data-control-layout="row"
					class={a.row}
					onClick={() => props.host.openBot(props.bot.id, props.bot.name)}
				>
					<span class={a.line1}>
						<svg class={a.glyph} viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
							<path d={BOT_ICON_PATH} />
						</svg>
						<span class={a.name}>{props.bot.name}</span>
						<Show when={count() > 0}>
							<span class={a.workers}>
								{count() === 1
									? t("agentsSection.worker", "1 worker")
									: t("agentsSection.workers", "{count} workers", { count: String(count()) })}
							</span>
						</Show>
						<span class={cx(a.pill, props.bot.status === "error" ? a.blocked : a[props.bot.status])}>
							{BOT_STATUS[props.bot.status]()}
						</span>
					</span>
					<Show when={props.bot.detail}>
						{(detail) => (
							<span class={a.line3}>
								<span class={a.intent} title={detail()}>
									{detail()}
								</span>
							</span>
						)}
					</Show>
				</button>
			</div>
			<Show when={count() > 0 && !folded()}>
				<div class={a.workersList}>
					<For each={props.workers}>{(row) => <AgentRowView row={row} tree={props.host} nested />}</For>
				</div>
			</Show>
		</div>
	);
};

/** Every session of every repository in one tree: bots, agents, then terminals without an agent. */
export const AgentsTab: Component<{ host?: AgentsTabHost }> = (props) => {
	onMount(() => onCleanup(waitingItemsStore.retain({ health: true })));
	const host = () => props.host ?? mainWindowHost;
	const tree = () => agentsSection.tree();
	const bots = () => waitingItemsStore.snapshot()?.bots ?? [];
	const total = () => tree().counts.total;
	const working = () => String(tree().counts.working);
	return (
		<>
			<div class={cx(s.body, a.tree)} data-testid="agents-tree">
				<Show when={waitingItemsStore.failed() || waitingItemsStore.liveFailed()}>
					<div class={s.health} role="status">
						<span>{t("agentsTab.healthUnavailable", "Agent health is unavailable")}</span>
						<Button size="compact" onClick={() => void waitingItemsStore.refresh()}>
							{t("agentsTab.refreshHealth", "Refresh health")}
						</Button>
					</div>
				</Show>
				<Show when={total() === 0 && bots().length === 0}>
					<p class={s.notice}>{t("agentsTab.empty", "No active terminals")}</p>
				</Show>
				<Show when={bots().length > 0}>
					<AgentBlock tree block="bots" count={bots().length} label={t("agentsSection.bots", "Bots")} summary={null}>
						<For each={bots()}>
							{(bot) => <BotTreeRow bot={bot} workers={tree().botWorkers[bot.id] ?? []} host={host()} />}
						</For>
					</AgentBlock>
				</Show>
				<Show when={tree().agents.length > 0}>
					<AgentBlock
						tree
						block="active"
						count={tree().counts.agents}
						label={t("agentsSection.agents", "Agents")}
						summary={null}
					>
						<For each={tree().agents}>{(row) => <AgentRowView row={row} tree={host()} />}</For>
					</AgentBlock>
				</Show>
				<Show when={tree().shells.length > 0}>
					<AgentBlock
						tree
						block="terminals"
						count={tree().shells.length}
						label={t("agentsTab.terminals", "Terminals")}
						summary={null}
					>
						<For each={tree().shells}>{(row) => <AgentRowView row={row} tree={host()} />}</For>
					</AgentBlock>
				</Show>
			</div>
			<div class={s.footer}>
				<span>
					{total() === 1
						? t("agentsTab.summaryOne", "1 terminal · {working} working", { working: working() })
						: t("agentsTab.summary", "{total} terminals · {working} working", {
								total: String(total()),
								working: working(),
							})}
				</span>
				<Button variant="ghost" size="compact" onClick={() => host().openRuns()}>
					{t("agentsTab.recentRuns", "Recent runs")}
				</Button>
			</div>
		</>
	);
};
