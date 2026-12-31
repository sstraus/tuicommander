import { For, Show } from "solid-js";
import type { RunView } from "./neutralInspectionTypes";
import s from "./WorkflowDesigner.module.css";

/** Colour family of a run's status dot. */
export function runTone(run: RunView | undefined): "live" | "attention" | "done" | "failed" | "ended" {
	if (!run) return "ended";
	if (run.waiting_on_approval || run.resource_waits?.length) return "attention";
	switch (run.status.type) {
		case "completed":
			return "done";
		case "failed":
			return "failed";
		case "expired":
		case "cancelled":
		case "limited":
			return "ended";
		default:
			return "live";
	}
}

/** Ledger states whose own word is not readable; the others are shown as they are. */
const STATE_WORDS: Record<string, string> = {
	expired: "timed out",
	limited: "limit reached",
	resource_wait: "waiting for a resource",
	timer_wait: "waiting for a timer",
	unvisited: "not reached",
};
export const stateWord = (state: string) => STATE_WORDS[state] ?? state.replaceAll("_", " ");

/** Today shows the time, anything older the date; the full timestamp stays in the tooltip. */
function shortTime(ms: number): string {
	const date = new Date(ms);
	return date.toDateString() === new Date().toDateString()
		? date.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" })
		: date.toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

/** Ordering and waiting state are supplied by the run ledger. */
export function RunList(props: { runs: RunView[]; selected: string; empty: string; onSelect: (id: string) => void }) {
	return (
		<section aria-label="Active and recent runs" class={s.runsListBody}>
			<Show when={props.runs.length} fallback={<p class={s.runPaneEmpty}>{props.empty}</p>}>
				<For each={props.runs}>
					{(run) => (
						<button
							type="button"
							data-control-layout="row"
							class={s.runRow}
							aria-pressed={props.selected === run.id}
							title={`${run.id} · updated ${new Date(run.updated_ms).toLocaleString()}`}
							onClick={() => props.onSelect(run.id)}
						>
							<i class={s.runDot} data-status={runTone(run)} />
							<strong>
								{run.name} · revision {run.publication.revision}
							</strong>
							<time>{shortTime(run.updated_ms)}</time>
							<span>
								{run.waiting_on_approval
									? "Waiting for approval"
									: run.resource_waits?.length
										? `Waiting on resource ${run.resource_waits[0].resource}, held by run ${run.resource_waits[0].owner_run}`
										: stateWord(run.status.type)}{" "}
								· {run.current_node}
							</span>
						</button>
					)}
				</For>
			</Show>
		</section>
	);
}
