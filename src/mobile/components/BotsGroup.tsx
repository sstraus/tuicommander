import { createSignal, For, lazy, onCleanup, onMount, Show } from "solid-js";
import { ROBOT_HEAD } from "../../components/ui/SubAgentIcon";
import { t } from "../../i18n";
import { waitingItemsStore } from "../../stores/waitingItems";
import c from "./BotsGroup.module.css";
import { SkeletonRow } from "./SkeletonRow";

// Setup is rare: keep the desktop form out of the initial mobile graph.
const BotForm = lazy(() => import("../../components/Bots/BotForm").then((module) => ({ default: module.BotForm })));

/** The phone opens the bot's existing conversation, not another chat surface. */
export function BotsGroup() {
	onMount(() => onCleanup(waitingItemsStore.retain()));
	const bots = () => waitingItemsStore.snapshot()?.bots ?? [];
	const [creating, setCreating] = createSignal(false);
	const create = () => {
		// The form needs the configured ego path. Load the store on demand: it exceeds the mobile entry budget.
		void import("../../stores/settings").then(({ settingsStore }) => settingsStore.hydrate({ notifyOnError: false }));
		setCreating(true);
	};
	const open = (id: string) => {
		const url = new URL(location.href);
		url.searchParams.set("bot", id);
		url.searchParams.delete("session");
		url.searchParams.delete("request");
		url.searchParams.delete("repo");
		location.assign(url.href);
	};
	return (
		<section class={c.group} aria-label={t("bots.title", "Bots")}>
			<h2>{t("bots.title", "Bots")}</h2>
			<Show when={waitingItemsStore.snapshot()} fallback={<SkeletonRow />}>
				<For
					each={bots()}
					fallback={
						<button type="button" data-control-layout="row" class={c.row} onClick={create}>
							<svg viewBox="0 0 16 16" width="20" height="20" fill="currentColor" aria-hidden="true">
								<path d={ROBOT_HEAD} />
							</svg>
							<span class={c.content}>
								<strong>{t("bots.setUp", "Set up a bot")}</strong>
								<span>{t("bots.setUpDetail", "Orchestrator or Architect conversation")}</span>
							</span>
						</button>
					}
				>
					{(bot) => (
						<button type="button" data-control-layout="row" class={c.row} onClick={() => open(bot.id)}>
							<svg viewBox="0 0 16 16" width="20" height="20" fill="currentColor" aria-hidden="true">
								<path d={ROBOT_HEAD} />
							</svg>
							<span class={c.content}>
								<strong>{bot.name}</strong>
								<span>{bot.detail || bot.status}</span>
							</span>
							<span class={c.count}>
								{bot.children.length === 1
									? t("agentsSection.worker", "1 worker")
									: t("agentsSection.workers", "{count} workers", { count: String(bot.children.length) })}
							</span>
						</button>
					)}
				</For>
			</Show>
			<Show when={creating()}>
				<BotForm onClose={() => setCreating(false)} onSaved={(bot) => open(bot.id)} />
			</Show>
		</section>
	);
}
