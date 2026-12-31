import { createSignal, For, Show } from "solid-js";
import { t } from "../../i18n";
import type { AutomationsStore } from "../../stores/automations";
import { terminalsStore } from "../../stores/terminals";
import { getSessionConnection } from "../../transportRuntime";
import { navigateToTerminal } from "../../utils/navigateToTerminal";
import { Button } from "../ui/Button";
import { Disclosure } from "../ui/Disclosure";
import s from "./AutomationsDialog.module.css";
import type { AutomationRun, RepairTarget } from "./contract";
import { RunRow } from "./RunRow";
import { runOutcome } from "./runOutcome";
import { WorktreeCleanup } from "./WorktreeCleanup";

/** Never resurrect a historical session or navigate to a different daemon. */
export function focusAutomationRun(run: AutomationRun, connectionId?: string): boolean {
	if (!run.session_id) return false;
	const id = terminalsStore.getTerminalForSession(run.session_id);
	const terminal = id ? terminalsStore.get(id) : undefined;
	if (
		!id ||
		!terminal ||
		terminal.suspended ||
		terminal.shellState === "exited" ||
		getSessionConnection(run.session_id) !== connectionId
	)
		return false;
	navigateToTerminal(id);
	return true;
}

export function RunOutput(props: { run: AutomationRun }) {
	return (
		<section class={s.group} aria-label={t("automations.savedOutput", "Saved run output")}>
			<h3>
				{props.run.definition.name} — {runOutcome(props.run.status, false)}
			</h3>
			<p>{props.run.presentation?.cause}</p>
			<p>
				{t("automations.savedRecordNotice", "Saved run record. Opening this view does not start a replacement run.")}
			</p>
			<Disclosure summary={t("automations.technicalDetails", "Technical details")}>
				<p>{props.run.reason || t("automations.reasonUnavailable", "No reason recorded")}</p>
				<code>{props.run.id}</code>
				<Show when={props.run.precheck}>
					<pre class={s.output}>{props.run.precheck?.stderr.text || props.run.precheck?.stdout.text}</pre>
				</Show>
			</Disclosure>
			<dl>
				<dt>{t("automations.repository", "Repository")}</dt>
				<dd>{props.run.definition.repository}</dd>
				<dt>{t("automations.recordedWorkspace", "Workspace")}</dt>
				<dd>{props.run.workspace ?? t("automations.noWorkspace", "No workspace was recorded.")}</dd>
				<dt>{t("automations.runConfig", "Run config")}</dt>
				<dd>{props.run.definition.run_config}</dd>
			</dl>
			<For
				each={[
					{ label: "stdout", output: props.run.stdout },
					{ label: "stderr", output: props.run.stderr },
				]}
			>
				{({ label, output }) => (
					<div>
						<h4>{label}</h4>
						<pre class={s.output}>{output.text || t("automations.noOutput", "No saved output.")}</pre>
						<Show when={output.truncated}>
							<p>{t("automations.outputTruncated", "Saved output was truncated by the backend.")}</p>
						</Show>
					</div>
				)}
			</For>
		</section>
	);
}

export function RunsView(props: {
	store: AutomationsStore;
	connectionId?: string;
	onNavigate: () => void;
	onFix: (id: string, target: RepairTarget) => void;
}) {
	const [selected, setSelected] = createSignal<AutomationRun>();
	return (
		<section class={s.history} aria-label={t("automations.runs", "Runs")}>
			<div class={s.row}>
				<h3>{t("automations.runs", "Runs")}</h3>
				<Button type="button" disabled={props.store.runsLoading()} onClick={() => void props.store.loadRuns()}>
					{t("automations.refreshHistory", "Refresh history")}
				</Button>
			</div>
			<div class={s.summaries}>
				<For each={["24h", "7d"]}>
					{(window) => (
						<section class={s.group}>
							<h4>{window}</h4>
							<Show when={props.store.summaries()[window]}>
								{(summary) => (
									<>
										<strong>
											{t("automations.totalRuns", "Total runs")}: {summary().total}
										</strong>
										<For each={Object.entries(summary().by_status)}>
											{([status, count]) => (
												<span>
													{runOutcome(status as AutomationRun["status"], false)}: {count}
												</span>
											)}
										</For>
									</>
								)}
							</Show>
						</section>
					)}
				</For>
			</div>
			<Show when={props.store.runsLoading()}>
				<p role="status">{t("automations.loadingHistory", "Loading history…")}</p>
			</Show>
			<Show when={!props.store.runsLoading() && props.store.allRuns().length === 0}>
				<p>{t("automations.noRuns", "No recent runs.")}</p>
			</Show>
			<ol>
				<For each={props.store.allRuns()}>
					{(run) => (
						<RunRow
							run={run}
							busy={props.store.busy()}
							onFix={props.onFix}
							onView={(run) => {
								if (focusAutomationRun(run, props.connectionId)) props.onNavigate();
								else {
									setSelected(run);
									void props.store
										.run(run.id)
										.then((whole) => setSelected((current) => (current?.id === run.id ? whole : current)))
										.catch(() => undefined);
								}
							}}
						>
							<WorktreeCleanup run={run} connectionId={props.connectionId} />
						</RunRow>
					)}
				</For>
			</ol>
			<div class={s.row}>
				<Button
					type="button"
					disabled={props.store.runsLoading() || props.store.runsOffset() === 0}
					onClick={() => void props.store.loadRuns(Math.max(0, props.store.runsOffset() - 20))}
				>
					{t("automations.previousRuns", "Previous runs")}
				</Button>
				<Button
					type="button"
					disabled={props.store.runsLoading() || !props.store.hasMoreRuns()}
					onClick={() => void props.store.loadRuns(props.store.runsOffset() + 20)}
				>
					{t("automations.nextRuns", "Next runs")}
				</Button>
			</div>
			<Show when={selected()}>{(run) => <RunOutput run={run()} />}</Show>
		</section>
	);
}
