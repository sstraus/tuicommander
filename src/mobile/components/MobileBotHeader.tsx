import { type JSX, Show } from "solid-js";
import type { BotWorkspace } from "../../components/Bots/types";
import { Button } from "../../components/ui";
import { t } from "../../i18n";
import type { BotSidebarRow } from "../../stores/waitingItems";
import styles from "../screens/SessionDetailScreen.module.css";

export function MobileBotHeader(props: {
	view?: BotWorkspace;
	/** From the shared bot projection, as in the phone list and the desktop sidebar. */
	status?: BotSidebarRow["status"];
	onBack: () => void;
	onInfo: () => void;
	menu?: JSX.Element;
	/** The Needs you chip: this header replaces the app title bar. */
	needsYou?: JSX.Element;
}) {
	return (
		<header class={styles.header}>
			<Button
				shape="icon"
				variant="ghost"
				class={styles.backBtn}
				onClick={props.onBack}
				aria-label={t("bots.backToChat", "Back to AI Chat")}
			>
				<svg
					width="20"
					height="20"
					viewBox="0 0 24 24"
					fill="none"
					stroke="currentColor"
					stroke-width="2"
					aria-hidden="true"
				>
					<path d="M15 18l-6-6 6-6" />
				</svg>
			</Button>
			<button
				type="button"
				data-control-layout="row"
				class={styles.headerInfo}
				onClick={props.onInfo}
				disabled={!props.view}
				aria-label={t("bots.info", "Bot information")}
			>
				<span class={styles.nameRow}>
					<span
						class={styles.headerStateDot}
						data-state={props.status ?? "unknown"}
						aria-label={props.status ?? "unknown"}
						role="img"
					/>
					<span class={styles.agentName}>{props.view?.bot.name ?? t("bots.title", "Bots")}</span>
				</span>
				<Show when={props.view}>
					{(view) => (
						<span class={styles.project}>
							{view().bot.botType === "architect"
								? t("bots.architect", "Architect")
								: t("bots.orchestrator", "Orchestrator")}
							<Show when={view().crew.length > 0}>
								{" · "}
								<span
									class={styles.headerCrew}
									role="img"
									aria-label={`${t("bots.crew", "Crew")} ${view().crew.length}`}
								>
									<svg width="10" height="10" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
										<path d="M6 2a3 3 0 1 0 0 6 3 3 0 0 0 0-6Zm5 1a2 2 0 1 0 0 4 2 2 0 0 0 0-4ZM1 13a5 5 0 0 1 10 0v1H1v-1Zm11.5 1v-1a6.5 6.5 0 0 0-1.1-3.6A4 4 0 0 1 15 13v1h-2.5Z" />
									</svg>
									{view().crew.length}
								</span>
							</Show>
							{" · "}
							{view().contextPercent == null ? "—" : `${view().contextPercent}%`}
							<Show when={view().problem?.missing}> · {t("bots.cannotStart", "Cannot start")}</Show>
							<Show when={view().bot.triggersPaused}> · {t("bots.triggersPaused", "Triggers paused")}</Show>
						</span>
					)}
				</Show>
			</button>
			{props.needsYou}
			{props.menu}
		</header>
	);
}
