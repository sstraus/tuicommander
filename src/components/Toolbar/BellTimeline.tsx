import { type Component, createEffect, createMemo, createSignal, For, onCleanup, Show } from "solid-js";
import { t } from "../../i18n";
import { openTaskConversation } from "../../services/taskNavigation";
import { progressStore } from "../../stores/progress";
import { repositoriesStore } from "../../stores/repositories";
import { terminalsStore } from "../../stores/terminals";
import {
	isSystemError,
	TIMELINE_FILTERS,
	type TimelineEvent,
	type TimelineFilter,
	timelineStore,
} from "../../stores/timeline";
import { workflowsUi } from "../../stores/workflowsUi";
import { cx } from "../../utils";
import { navigateToTerminal } from "../../utils/navigateToTerminal";
import { pathBasename } from "../../utils/pathUtils";
import { Button, ChevronIcon, Input, SegmentedControl } from "../ui";
import s from "./BellTimeline.module.css";

const REFRESH_MS = 15_000;
const DAY_MS = 86_400_000;

const FILTER_LABELS: Record<TimelineFilter, () => string> = {
	all: () => t("bell.filterAll", "All"),
	agents: () => t("bell.filterAgents", "Agents"),
	workflows: () => t("bell.filterWorkflows", "Workflows"),
	git: () => t("bell.filterGit", "Git"),
	plugins: () => t("bell.filterPlugins", "Plugins"),
};

function dotClass(event: TimelineEvent): string {
	switch (event.kind) {
		case "system-error":
		case "workflow-failed":
			return s.dotError;
		case "agent-blocked":
			return s.dotWarn;
		case "workflow-running":
			return s.dotLive;
		case "agent-finished":
		case "workflow-completed":
			return s.dotOk;
		default:
			return "";
	}
}

function dayLabel(ts: number): string {
	const startOfToday = new Date().setHours(0, 0, 0, 0);
	if (ts >= startOfToday) return t("bell.today", "Today");
	if (ts >= startOfToday - DAY_MS) return t("bell.yesterday", "Yesterday");
	return new Date(ts).toLocaleDateString(undefined, { weekday: "short", day: "numeric", month: "short" });
}

function timeLabel(ts: number): string {
	return new Date(ts).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
}

function detailLine(event: TimelineEvent): string | undefined {
	if (event.run) {
		const steps = event.run.total > 0 ? `${event.run.done}/${event.run.total} · ` : "";
		return `${steps}${event.run.step}${event.detail ? ` · ${event.detail}` : ""}`;
	}
	return event.detail;
}

const SEARCH_DEBOUNCE_MS = 250;

function openEvent(event: TimelineEvent, close: () => void): void {
	if (isSystemError(event)) void timelineStore.acknowledge(event);
	const link = event.link;
	if (!link) return;
	if (link.kind === "terminal") {
		const id = terminalsStore.findBySessionId(link.target);
		if (id) navigateToTerminal(id);
		else return;
	} else if (link.kind === "workflow-run" && event.repoPath) {
		workflowsUi.openRun(event.repoPath, link.target);
	} else if (link.kind === "url") {
		void openTaskConversation(link.target);
	} else return;
	close();
}

/** Bell body: history and system events, one line each. Live state stays in the sidebar. */
export const BellTimeline: Component<{ close: () => void }> = (props) => {
	const [filter, setFilter] = createSignal<TimelineFilter>("all");
	const [search, setSearch] = createSignal("");
	// The backend query follows the input after a pause, not on every keystroke.
	const [searchQuery, setSearchQuery] = createSignal("");
	createEffect(() => {
		const text = search();
		const timer = setTimeout(() => setSearchQuery(text), SEARCH_DEBOUNCE_MS);
		onCleanup(() => clearTimeout(timer));
	});
	const [scoped, setScoped] = createSignal(true);
	const scopeRepo = () => (scoped() ? (repositoriesStore.state.activeRepoPath ?? null) : null);

	createEffect(() => {
		const f = filter();
		const repo = scopeRepo();
		const q = searchQuery();
		const load = () => void timelineStore.refresh(f, repo, q);
		load();
		const timer = setInterval(load, REFRESH_MS);
		onCleanup(() => clearInterval(timer));
	});

	const groups = createMemo(() => {
		const out: { label: string; events: TimelineEvent[] }[] = [];
		for (const event of timelineStore.events()) {
			const label = dayLabel(event.tsMs);
			const last = out.at(-1);
			if (last?.label === label) last.events.push(event);
			else out.push({ label, events: [event] });
		}
		return out;
	});

	return (
		<div class={s.timeline}>
			<div class={s.controls}>
				<SegmentedControl
					aria-label={t("bell.filter", "Timeline filter")}
					options={TIMELINE_FILTERS.map((id) => ({ id, label: FILTER_LABELS[id]() }))}
					value={filter()}
					onChange={setFilter}
				/>
				<div class={s.scopeRow}>
					<Input
						compact
						class={s.search}
						type="search"
						placeholder={t("bell.search", "Search history…")}
						value={search()}
						onInput={(e) => setSearch(e.currentTarget.value)}
					/>
					<Show when={repositoriesStore.state.activeRepoPath}>
						{(path) => (
							<Button
								size="compact"
								variant="ghost"
								aria-pressed={scoped()}
								title={t("bell.scopeTitle", "Toggle between this repository and all repositories")}
								onClick={() => setScoped(!scoped())}
							>
								{scoped() ? pathBasename(path()) : t("bell.allRepos", "all repos")}
								<span class={s.chevron}>
									<ChevronIcon />
								</span>
							</Button>
						)}
					</Show>
				</div>
			</div>
			<div class={s.rows}>
				<Show when={groups().length > 0} fallback={<div class={s.empty}>{t("bell.empty", "No events yet")}</div>}>
					<For each={groups()}>
						{(group) => (
							<>
								<div class={s.dayHeader}>{group.label}</div>
								<For each={group.events}>
									{(event) => {
										const body = (
											<>
												<span class={cx(s.dot, dotClass(event))} />
												<span class={s.body}>
													<span class={s.line}>
														<b>{event.title}</b> {event.text}
													</span>
													<Show when={detailLine(event)}>{(d) => <span class={s.detail}>{d()}</span>}</Show>
												</span>
												<span class={s.time}>{timeLabel(event.tsMs)}</span>
											</>
										);
										return event.link || isSystemError(event) ? (
											<button
												type="button"
												class={s.row}
												data-control-layout="row"
												data-testid="bell-row"
												onClick={() => openEvent(event, props.close)}
											>
												{body}
											</button>
										) : (
											<div class={`${s.row} ${s.staticRow}`} data-testid="bell-row">
												{body}
											</div>
										);
									}}
								</For>
							</>
						)}
					</For>
				</Show>
			</div>
			<div class={s.footer}>
				<Button
					size="compact"
					variant="ghost"
					onClick={() => {
						props.close();
						progressStore.open(repositoriesStore.state.activeRepoPath);
					}}
				>
					{t("bell.fullJournal", "Full journal ↗")}
				</Button>
			</div>
		</div>
	);
};
