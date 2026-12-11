import { createSignal, createUniqueId, For, lazy, onCleanup, onMount, Show, Suspense } from "solid-js";
import { OutsideRequestActions } from "../../components/shared/OutsideRequestActions";
import { Button } from "../../components/ui/Button";
import { revealWaitingItem } from "../../hooks/useWaitingItems";
import { acpStore } from "../../stores/acp";
import { repositoriesStore } from "../../stores/repositories";
import { storiesUi } from "../../stores/storiesUi";
import { waitingItemsStore } from "../../stores/waitingItems";
import { workflowApprovals } from "../../stores/workflowApprovals";
import { pathBasename } from "../../utils/pathUtils";
import type { SessionInfo } from "../useSessions";
import styles from "./NeedsYou.module.css";
import { QuestionBanner, waitingSessions } from "./QuestionBanner";

const StoriesDialog = lazy(() =>
	import("../../components/StoriesDialog/StoriesDialog").then((m) => ({ default: m.StoriesDialog })),
);

export function NeedsYou(props: { sessions: SessionInfo[]; onNavigate: (id: string) => void }) {
	const [open, setOpen] = createSignal(false);
	const listId = createUniqueId();
	const items = () => waitingItemsStore.snapshot()?.items ?? [];
	const requests = () => Object.values(acpStore.state.connections).flatMap((connection) => connection.interactions);
	const count = () =>
		waitingSessions(props.sessions).length + workflowApprovals.pending().length + items().length + requests().length;
	onMount(() => onCleanup(waitingItemsStore.retain()));

	return (
		<>
			<Show when={count() > 0}>
				<section class={styles.section} aria-label="Needs you">
					<Button
						variant="hint"
						geometry="stretch"
						aria-expanded={open()}
						aria-controls={listId}
						onClick={() => setOpen(!open())}
					>
						Needs you ({count()})
						<svg width="12" height="12" viewBox="0 0 12 12" fill="currentColor" aria-hidden="true">
							<path d={open() ? "M1 8 6 3l5 5z" : "M1 4h10L6 9z"} />
						</svg>
					</Button>
					<div id={listId} class={styles.list} hidden={!open()}>
						<QuestionBanner sessions={props.sessions} onNavigate={props.onNavigate} />
						<For each={requests()}>
							{(request) => (
								<Button
									variant="ghost"
									geometry="stretch"
									onClick={() => {
										const query = new URLSearchParams({ session: request.sessionId, request: request.requestId });
										location.assign(`/mobile?${query}`);
									}}
								>
									AI Chat · {request.kind === "permission" ? request.request.title : request.request.message}
								</Button>
							)}
						</For>
						<For each={workflowApprovals.pending()}>
							{(question) => (
								<Button variant="ghost" geometry="stretch" onClick={() => workflowApprovals.open(question.id)}>
									{question.name} · Workflow approval
								</Button>
							)}
						</For>
						<For each={items()}>
							{(item) => (
								<div>
									<button
										type="button"
										data-control-layout="row"
										class={styles.item}
										onClick={() => revealWaitingItem(item)}
									>
										<span>{item.title}</span>
										<span class={styles.detail} title={item.project}>
											{repositoriesStore.state.repositories[item.project]?.displayName ??
												(pathBasename(item.project) || "Fabbrica")}
										</span>
									</button>
									<Show when={item.kind === "outside_request"}>
										<OutsideRequestActions item={item} class={styles.actions} />
									</Show>
								</div>
							)}
						</For>
					</div>
				</section>
			</Show>
			<Suspense>
				<Show when={storiesUi.visible() && storiesUi.location()} keyed>
					{(location) => (
						<StoriesDialog
							project={location.project}
							connectionId={location.connectionId}
							onClose={storiesUi.close}
							mobile
						/>
					)}
				</Show>
			</Suspense>
		</>
	);
}
