import { For, Show } from "solid-js";
import { t } from "../../i18n";
import { AutomationCard } from "./AutomationCard";
import s from "./AutomationsDialog.module.css";
import type { AutomationDefinition, AutomationHealth, AutomationListItem } from "./contract";

export function HealthList(props: {
	items: AutomationListItem[];
	search: string;
	selectedId?: string;
	busy: boolean;
	onSelect: (definition: AutomationDefinition) => void;
	onOpenRun: (id: string) => void;
}) {
	const groups: { health: AutomationHealth; label: string }[] = [
		{ health: "attention", label: t("automations.health.attention", "Needs attention") },
		{ health: "overdue", label: t("automations.health.overdue", "Overdue") },
		{ health: "healthy", label: t("automations.health.healthy", "Healthy") },
		{ health: "paused", label: t("automations.health.paused", "Paused") },
	];
	const visible = (item: AutomationListItem) =>
		`${item.definition.name} ${item.definition.repository}`
			.toLocaleLowerCase()
			.includes(props.search.toLocaleLowerCase());
	return (
		<>
			<div class={s.healthCounts} aria-label={t("automations.healthSummary", "Automation health")}>
				<For each={groups}>
					{(group) => (
						<span data-health={group.health}>
							<strong>{props.items.filter((item) => (item.health ?? "healthy") === group.health).length}</strong>{" "}
							{group.label}
						</span>
					)}
				</For>
			</div>
			<For each={groups}>
				{(group) => {
					const items = () =>
						props.items.filter((item) => (item.health ?? "healthy") === group.health && visible(item));
					return (
						<Show when={items().length}>
							<section class={s.healthGroup}>
								<h3>
									{group.label} <span>{items().length}</span>
								</h3>
								<For each={items()}>
									{(item) => (
										<AutomationCard
											item={item}
											selected={props.selectedId === item.definition.id}
											disabled={props.busy}
											onSelect={() => props.onSelect(item.definition)}
											onOpenRun={props.onOpenRun}
										/>
									)}
								</For>
							</section>
						</Show>
					);
				}}
			</For>
			<Show when={props.items.length > 0 && !props.items.some(visible)}>
				<p class={s.empty}>{t("automations.noMatches", "No matching automations.")}</p>
			</Show>
		</>
	);
}
