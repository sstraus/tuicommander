import { createSignal, For, type JSX, Show } from "solid-js";
import type { WorkItemProvider } from "../../plugins/workItemProvider";
import type { WorkItem, WorkItemDetail } from "../../types/work-items.gen";
import { Button } from "../ui/Button";
import { CardMenu } from "./board/CardMenu";
import s from "./StartWorkMenu.module.css";
import { START_WORK_NEEDS_REPO, useStartWork } from "./startWork";

/** Card menu: the provider's start_work actions for one item, read from its detail when opened, then the moves. */
export function StartWorkMenu(props: {
	provider: WorkItemProvider;
	item: WorkItem;
	repoPath?: string;
	moveItems: (close: () => void) => JSX.Element;
}) {
	const start = useStartWork();
	const [detail, setDetail] = createSignal<WorkItemDetail>();
	const [loadError, setLoadError] = createSignal("");
	async function load() {
		if (detail()) return;
		setLoadError("");
		try {
			setDetail(await props.provider.detail(props.item.reference));
		} catch (cause) {
			setLoadError(cause instanceof Error ? cause.message : String(cause));
		}
	}
	const actions = () => detail()?.actions.filter((action) => action.kind === "start_work") ?? [];
	function run() {
		const value = detail();
		if (value && props.repoPath) void start.run(props.provider, value, props.repoPath);
	}
	return (
		<div class={s.menu}>
			<CardMenu itemKey={props.item.key} onOpen={() => void load()}>
				{(close) => (
					<>
						<Show when={!detail() && !loadError()}>
							<span class={s.note}>Loading…</span>
						</Show>
						<Show when={loadError()}>
							<span class={s.note} role="alert">
								{loadError()}
							</span>
						</Show>
						<For each={actions()}>
							{(action) => (
								<Button
									type="button"
									role="menuitem"
									variant="ghost"
									disabled={start.pending() || !action.enabled || !props.repoPath}
									title={action.disabledReason ?? (props.repoPath ? undefined : START_WORK_NEEDS_REPO)}
									onClick={() => {
										close();
										run();
									}}
								>
									{action.name}
								</Button>
							)}
						</For>
						{props.moveItems(close)}
					</>
				)}
			</CardMenu>
			<Show when={start.pending()}>
				<span class={s.note}>Starting…</span>
			</Show>
			<Show when={start.startedBranch()}>
				{(branch) => (
					<span class={s.note} role="status">
						Started work on {branch()}
					</span>
				)}
			</Show>
			<Show when={start.failure()}>
				{(message) => (
					<span class={s.error} role="alert">
						{message()}
						<Button type="button" onClick={run}>
							Retry start work
						</Button>
					</span>
				)}
			</Show>
		</div>
	);
}
