import { createEffect, createSignal, For, onCleanup, Show, untrack } from "solid-js";
import { t } from "../../i18n";
import type { WorkItemBoardDiscovery, WorkItemProvider } from "../../plugins/workItemProvider";
import type { WorkItemBoard, WorkItemRef } from "../../types/work-items.gen";
import { Select } from "../ui/Select";
import { createBoardPages } from "./board/createBoardPages";
import { TasksBoard } from "./board/TasksBoard";
import { StartWorkMenu } from "./StartWorkMenu";
import s from "./TasksShell.module.css";
import { TasksState } from "./TasksState";

/** Loads one provider board and feeds it to the host board; moves go back through the provider. */
export function TasksBoardView(props: {
	provider: WorkItemProvider;
	visible?: boolean;
	/** Repository that Start work creates its worktree in. */
	repoPath?: string;
	onOpen: (reference: WorkItemRef) => void;
	onConfigure?: () => void;
}) {
	const [boardId, setBoardId] = createSignal("");
	const pages = createBoardPages();
	const [boards, setBoards] = createSignal<readonly WorkItemBoard[]>([]);
	const [discoveryError, setDiscoveryError] = createSignal<string | null>(null);
	const [discovering, setDiscovering] = createSignal(false);
	const [discoveryInfo, setDiscoveryInfo] = createSignal<WorkItemBoardDiscovery>();
	const concept = () => discoveryInfo()?.concept ?? `${props.provider.name} boards`;
	let discovery: AbortController | undefined;
	function discover(provider: WorkItemProvider, reset: boolean) {
		discovery?.abort();
		const controller = new AbortController();
		discovery = controller;
		if (reset) {
			setBoards(provider.boards);
			setDiscoveryInfo(provider.boardDiscovery);
		}
		setDiscoveryError(null);
		setDiscovering(!!provider.listBoards);
		if (provider.listBoards)
			void provider
				.listBoards(controller.signal)
				.then((next) => {
					if (!controller.signal.aborted) {
						setDiscoveryInfo(provider.boardDiscovery);
						setBoards(next);
					}
				})
				.catch((error) => {
					if (!controller.signal.aborted) setDiscoveryError(error instanceof Error ? error.message : String(error));
				})
				.finally(() => {
					if (!controller.signal.aborted) setDiscovering(false);
				});
	}
	createEffect(() => {
		const provider = props.provider;
		if (props.visible === false) return;
		discover(provider, true);
	});
	onCleanup(() => discovery?.abort());
	const selected = () => boards().find((board) => board.id === boardId()) ?? boards()[0];
	createEffect(() => {
		const provider = props.provider;
		const id = selected()?.id ?? "";
		if (props.visible === false) {
			pages.cancel();
			return;
		}
		untrack(() => pages.select(provider, id));
	});
	onCleanup(pages.cancel);
	const emptyBoard = () => {
		const page = pages.page();
		return !!page && !page.nextCursor && page.lanes.every((lane) => lane.cards.length === 0);
	};

	return (
		<section class={s.view} aria-label="Tasks board">
			<Show when={boards().length > 1}>
				<label class={s.boardPicker}>
					Board
					<Select value={selected()?.id} onChange={(event) => setBoardId(event.currentTarget.value)}>
						<For each={boards()}>{(board) => <option value={board.id}>{board.name}</option>}</For>
					</Select>
				</label>
			</Show>
			<Show when={discovering() || pages.loading()}>
				<TasksState
					kind="loading"
					compact={!!pages.page() && !emptyBoard()}
					title={
						discovering()
							? t("tasks.states.loadingBoardsContext", "Loading {concept} for {account}…", {
									concept: concept(),
									account: props.provider.accountId,
								})
							: t("tasks.states.loadingNamedBoard", "Loading board {board}…", { board: selected()?.name ?? "" })
					}
					description={t("tasks.states.loadingDescription", "Waiting for the provider. Your results will appear here.")}
				/>
			</Show>
			<Show when={discoveryError() || pages.error()}>
				<TasksState
					kind="error"
					compact={!!pages.page() && !emptyBoard()}
					cachedAt={pages.cachedAt()}
					limit={pages.limit()}
					title={
						pages.page() && !emptyBoard()
							? t("tasks.states.stale", "Showing previously loaded data")
							: discoveryError()
								? t("tasks.states.discoveryFailure", "Could not load {concept} for {account}", {
										concept: concept(),
										account: props.provider.accountId,
									})
								: t("tasks.states.namedBoardFailure", "Could not load board {board}", { board: selected()?.name ?? "" })
					}
					description={t(
						"tasks.states.failureDescription",
						"The provider request failed. Retry to request fresh data.",
					)}
					detail={discoveryError() || pages.error()}
					disabled={discovering() || pages.loading() || props.visible === false}
					onAction={() => (discoveryError() ? discover(props.provider, false) : void pages.refresh())}
				/>
			</Show>
			<Show when={!selected() && !discovering() && !discoveryError()}>
				<TasksState
					kind="empty"
					title={t("tasks.states.noProviderBoards", "No {concept} found", { concept: concept() })}
					description={t(
						"tasks.states.noProviderBoardsDescription",
						"Create one in your provider, or check that this account can access an existing one. Then refresh.",
					)}
					detail={
						discoveryInfo()?.owners.length
							? t("tasks.states.searchedOwners", "Owners searched: {owners}", {
									owners: discoveryInfo()?.owners.join(", ") ?? "",
								})
							: undefined
					}
					disabled={props.visible === false}
					actionLabel={props.onConfigure ? t("tasks.states.providerSettings", "Provider settings") : undefined}
					onAction={props.onConfigure ?? (() => discover(props.provider, false))}
				/>
			</Show>
			<Show when={emptyBoard() && !pages.loading() && !discovering() && !pages.error() && !discoveryError()}>
				<TasksState
					kind="empty"
					title={t("tasks.states.emptyBoard", "This board has no cards")}
					description={t(
						"tasks.states.emptyBoardDescription",
						"Add items to this board in your provider, then retry to load them here.",
					)}
					disabled={props.visible === false}
					onAction={() => void pages.refresh()}
				/>
			</Show>
			<Show when={!emptyBoard() ? pages.page() : undefined}>
				{(snapshot) => (
					<>
						<Show when={snapshot().board.writeDisabledReason}>
							<p role="status">{snapshot().board.writeDisabledReason}</p>
						</Show>
						<TasksBoard
							scopeKey={JSON.stringify([props.provider.providerId, props.provider.accountId])}
							board={snapshot().board}
							lanes={snapshot().lanes}
							onMove={async (reference, action) => {
								try {
									return await props.provider.act(reference, action);
								} catch (error) {
									// Re-read provider permissions after a rejected write; retain the move error.
									void pages.refresh();
									throw error;
								}
							}}
							onUpdated={() => void pages.refresh()}
							hasMore={!!snapshot().nextCursor}
							loadingMore={pages.loading()}
							onMore={() => void pages.more()}
							onOpen={props.onOpen}
							cardActions={(card, moveItems) => (
								<StartWorkMenu
									provider={props.provider}
									item={card.item}
									repoPath={props.repoPath}
									moveItems={moveItems}
								/>
							)}
						/>
					</>
				)}
			</Show>
		</section>
	);
}
