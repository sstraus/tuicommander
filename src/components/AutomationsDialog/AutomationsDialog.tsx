import { createEffect, createSignal, onCleanup, onMount, Show } from "solid-js";
import { t } from "../../i18n";
import { automationsUi, createAutomationsStore } from "../../stores/automations";
import { registerModal } from "../../stores/modalStack";
import { pathBasename } from "../../utils/pathUtils";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import { SegmentedControl } from "../ui/SegmentedControl";
import s from "./AutomationsDialog.module.css";
import type { AutomationAdapter, RepairTarget } from "./contract";
import { DefinitionEditor } from "./DefinitionEditor";
import { DetailHistory } from "./DetailHistory";
import { HealthList } from "./HealthList";
import { RunsView } from "./RunsView";
import { createAutomationAdapter } from "./transportAdapter";

/** The project by name; the full path stays in the tooltip, as on the card. */
function Project(props: { path: string }) {
	return <p title={props.path}>{pathBasename(props.path.replace(/[\\/]+$/, "")) || props.path}</p>;
}

export function AutomationsDialog(props: { onClose: () => void; adapter?: AutomationAdapter; connectionId?: string }) {
	const store = createAutomationsStore(props.adapter ?? createAutomationAdapter(props.connectionId));
	const [editing, setEditing] = createSignal(false);
	const [repairTarget, setRepairTarget] = createSignal<RepairTarget>();
	const [tab, setTab] = createSignal<"definitions" | "runs">("definitions");
	const [search, setSearch] = createSignal("");
	const [confirmDelete, setConfirmDelete] = createSignal(false);
	let modalRoot: HTMLDivElement | undefined, searchInput: HTMLInputElement | undefined;
	registerModal(props.onClose, () => modalRoot);
	onMount(() => {
		searchInput?.focus();
		void store.refresh().then(() => {
			const first = store.items()[0];
			if (
				first &&
				!window.matchMedia("(max-width: 600px)").matches &&
				!store.draft() &&
				!editing() &&
				!automationsUi.requestedRun() &&
				!automationsUi.requestedRuns() &&
				!automationsUi.requestedDefinition()
			)
				choose(first.definition);
		});
	});
	onCleanup(() => store.dispose());
	const repair = async (id: string, target: RepairTarget = "run_config") => {
		setEditing(true);
		setRepairTarget(target);
		setTab("definitions");
		if (await store.openDefinition(id)) {
			void store.preview();
			void store.loadHistory();
		}
	};
	createEffect(() => {
		const id = automationsUi.requestedDefinition();
		if (id) void repair(id);
	});
	createEffect(() => {
		const id = automationsUi.requestedRun();
		if (id) {
			setTab("definitions");
			void store.openRun(id);
		}
	});
	createEffect(() => {
		if (automationsUi.requestedRuns()) {
			setTab("runs");
			void store.loadRuns();
		}
	});
	createEffect(() => {
		store.draft()?.id;
		setConfirmDelete(false);
	});
	const detailSelected = () => Boolean(store.draft() || store.openedRun() || store.historyLoading());
	const choose = (value: Parameters<typeof store.select>[0]) => {
		setEditing(false);
		setRepairTarget(undefined);
		store.select(value);
		void store.preview();
		void store.loadHistory();
	};
	return (
		<div
			class={s.overlay}
			onClick={(event) => {
				if (event.target === event.currentTarget) props.onClose();
			}}
		>
			<div ref={modalRoot} class={s.dialog} role="dialog" aria-modal="true" aria-labelledby="automations-title">
				<header class={s.header}>
					<div>
						<h2 id="automations-title">{t("automations.title", "Automations")}</h2>
						<p>{t("automations.machine", "Scheduled agent runs on this machine")}</p>
					</div>
					<Button
						shape="icon"
						type="button"
						aria-label={t("automations.close", "Close automations")}
						onClick={props.onClose}
					>
						<svg width="16" height="16" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
							<path d="m3 2 5 5 5-5 1 1-5 5 5 5-1 1-5-5-5 5-1-1 5-5-5-5z" />
						</svg>
					</Button>
				</header>
				<div class={s.tabs}>
					<SegmentedControl
						aria-label={t("automations.title", "Automations")}
						options={[
							{ id: "definitions", label: t("automations.list", "Automation definitions") },
							{ id: "runs", label: t("automations.runs", "Runs") },
						]}
						value={tab()}
						onChange={(value) => {
							setTab(value);
							if (value === "runs") void store.loadRuns();
						}}
					/>
				</div>
				<Show when={tab() === "runs"}>
					<main class={s.detail} role="tabpanel" aria-label={t("automations.runs", "Runs")}>
						<RunsView
							store={store}
							connectionId={props.connectionId}
							onNavigate={props.onClose}
							onFix={(id, target) => void repair(id, target)}
						/>
					</main>
				</Show>
				<Show when={tab() === "definitions"}>
					<div class={s.toolbar} data-detail-selected={detailSelected()}>
						<Button
							type="button"
							disabled={store.busy()}
							onClick={() => {
								setEditing(true);
								setRepairTarget(undefined);
								store.create();
								void store.preview();
							}}
						>
							{t("automations.new", "New automation")}
						</Button>
						<Button type="button" disabled={store.busy() || store.loading()} onClick={() => void store.refresh()}>
							{t("automations.refresh", "Refresh")}
						</Button>
						<Show when={automationsUi.botFilter()}>
							<span>{t("automations.botFilter", "Filtered to this bot")}</span>
						</Show>
						<Input
							ref={searchInput}
							aria-label={t("automations.search", "Search automations")}
							placeholder={t("automations.search", "Search automations")}
							value={search()}
							onInput={(event) => setSearch(event.currentTarget.value)}
						/>
					</div>
					<div
						class={s.content}
						data-detail-selected={detailSelected()}
						role="tabpanel"
						aria-label={t("automations.list", "Automation definitions")}
					>
						<aside class={s.sidebar} aria-label={t("automations.list", "Automation definitions")}>
							<Show when={store.loading()}>
								<p role="status">{t("automations.loading", "Loading automations…")}</p>
							</Show>
							<Show when={!store.loading() && !store.error() && store.items().length === 0}>
								<p class={s.empty}>
									{t("automations.empty", "No automations yet. Create one to schedule an agent run.")}
								</p>
							</Show>
							<HealthList
								items={store.items()}
								search={search()}
								selectedId={store.draft()?.id}
								busy={store.busy()}
								onSelect={choose}
								onOpenRun={(id) => {
									setEditing(false);
									void store.openRun(id);
								}}
							/>
						</aside>
						<main class={s.detail}>
							<Show when={store.draft() || store.openedRun()}>
								<Button
									class={s.mobileBack}
									type="button"
									onClick={() => {
										setEditing(false);
										setRepairTarget(undefined);
										store.select(undefined);
									}}
								>
									{t("automations.backToList", "Back to automations")}
								</Button>
							</Show>
							<Show when={store.historyLoading() && !store.openedRun()}>
								<p role="status">{t("automations.loadingHistory", "Loading history…")}</p>
							</Show>
							<Show when={store.openedRun()}>
								{(run) => (
									<header class={s.group}>
										<h3>{run().definition.name}</h3>
										<Project path={run().definition.repository} />
										<Show when={!store.draft()}>
											<p>
												{t(
													"automations.deletedHistory",
													"This automation was deleted. Its saved run history is read-only.",
												)}
											</p>
										</Show>
									</header>
								)}
							</Show>
							<Show
								when={store.draft()}
								fallback={
									<Show when={!store.openedRun() && !store.historyLoading()}>
										<p class={s.empty}>{t("automations.select", "Select an automation or create one.")}</p>
									</Show>
								}
							>
								<Show when={!store.openedRun()}>
									<header class={s.group}>
										<h3>{store.draft()?.name || t("automations.new", "New automation")}</h3>
										<Project path={store.draft()?.repository ?? ""} />
									</header>
								</Show>
								<Show
									when={
										store.items().find((item) => item.definition.id === store.draft()?.id)?.run_config_error &&
										!editing() &&
										!store.runs().some((run) => run.presentation?.fix === "run_config")
									}
								>
									<section class={s.group}>
										<p>{t("automations.configUnavailable", "Saved run configuration unavailable")}</p>
										<Button type="button" onClick={() => void repair(store.draft()!.id, "run_config")}>
											{t("automations.fix", "Fix")}
										</Button>
									</section>
								</Show>
								<Show when={(editing() || store.isNew()) && store.draft()?.id} keyed>
									{(_id) => <DefinitionEditor store={store} repairTarget={repairTarget()} />}
								</Show>
							</Show>
							<Show when={!store.isNew() && (store.draft() || store.openedRun())}>
								<DetailHistory
									store={store}
									connectionId={props.connectionId}
									onNavigate={props.onClose}
									onFix={(id, target) => void repair(id, target)}
								/>
							</Show>
						</main>
					</div>
				</Show>
				<div class={s.bannerAnchor}>
					<Show when={store.error()}>
						<div role="alert" class={`${s.error} ${s.banner}`}>
							{store.error()}
						</div>
					</Show>
					<Show when={store.notice()}>
						<div role="status" class={`${s.notice} ${s.banner}`}>
							{store.notice()}
						</div>
					</Show>
				</div>
				<Show when={tab() === "definitions" && store.draft()}>
					<footer class={s.footer}>
						<Show
							when={!confirmDelete()}
							fallback={
								<div class={s.confirm} role="group" aria-label={t("automations.confirmDelete", "Confirm delete")}>
									<p>{t("automations.deleteHint", "Delete this automation? Saved run history is kept.")}</p>
									<Button type="button" variant="danger" disabled={store.busy()} onClick={() => void store.remove()}>
										{t("automations.confirmDelete", "Confirm delete")}
									</Button>
									<Button type="button" onClick={() => setConfirmDelete(false)}>
										{t("automations.cancel", "Cancel")}
									</Button>
								</div>
							}
						>
							<Show when={!store.isNew()}>
								<Button
									type="button"
									variant="danger"
									class={s.delete}
									disabled={store.busy()}
									onClick={() => setConfirmDelete(true)}
								>
									{t("automations.delete", "Delete")}
								</Button>
							</Show>
							<Show when={!editing() && !store.isNew()}>
								<Button
									type="button"
									onClick={() => {
										setRepairTarget(undefined);
										setEditing(true);
									}}
								>
									{t("automations.edit", "Edit")}
								</Button>
							</Show>
							<Show when={!store.isNew()}>
								<Button
									type="button"
									disabled={store.busy()}
									onClick={() => void store.setEnabled(!store.draft()?.enabled)}
								>
									{store.draft()?.enabled ? t("automations.pause", "Pause") : t("automations.resume", "Resume")}
								</Button>
								<Button type="button" disabled={store.busy()} onClick={() => void store.runNow()}>
									{t("automations.runNow", "Run now")}
								</Button>
							</Show>
							<Show when={editing() || store.isNew()}>
								<div class={s.saveActions}>
									<Button
										type="button"
										onClick={() => {
											const item = store.items().find((item) => item.definition.id === store.draft()?.id);
											choose(item?.definition);
										}}
									>
										{t("automations.cancel", "Cancel")}
									</Button>
									<Button
										type="button"
										variant="primary"
										disabled={store.busy()}
										onClick={() =>
											void store.save().then(() => {
												if (!store.error()) {
													setEditing(false);
													setRepairTarget(undefined);
													void store.loadHistory();
												}
											})
										}
									>
										{t("automations.save", "Save")}
									</Button>
								</div>
							</Show>
						</Show>
					</footer>
				</Show>
			</div>
		</div>
	);
}
