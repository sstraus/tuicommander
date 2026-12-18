import { createSignal, For, lazy, onCleanup, onMount, Show } from "solid-js";
import { t } from "../../i18n";
import { waitingItemsStore } from "../../stores/waitingItems";
import c from "./BotsGroup.module.css";

// Setup is rare: keep the desktop form out of the initial mobile graph.
const BotForm = lazy(() => import("../../components/Bots/BotForm").then((module) => ({ default: module.BotForm })));
const BOT_ICON = "M3 4h10v9H3zM7 1h2v3H7zM5 6h2v2H5zm4 0h2v2H9zM5 10h6v1H5z";

/** The phone opens the bot's existing conversation, not another chat surface. */
export function BotsGroup() {
	onMount(() => onCleanup(waitingItemsStore.retain()));
	const bots = () => waitingItemsStore.snapshot()?.bots ?? [];
	const [creating, setCreating] = createSignal(false);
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
			<For
				each={bots()}
				fallback={
					<button type="button" data-control-layout="row" class={c.row} onClick={() => setCreating(true)}>
						<svg viewBox="0 0 16 16" width="20" height="20" fill="currentColor" aria-hidden="true">
							<path d={BOT_ICON} />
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
							<path d={BOT_ICON} />
						</svg>
						<span class={c.content}>
							<strong>{bot.name}</strong>
							<span>{bot.detail || bot.status}</span>
						</span>
						<span class={c.count}>
							{bot.children.length} {t("bots.children", "children")}
						</span>
					</button>
				)}
			</For>
			<Show when={creating()}>
				<BotForm onClose={() => setCreating(false)} onSaved={(bot) => open(bot.id)} />
			</Show>
		</section>
	);
}
