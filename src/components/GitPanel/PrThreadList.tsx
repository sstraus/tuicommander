import { type Component, createSignal, For, Show } from "solid-js";
import { t } from "../../i18n";
import { ReviewThreadView, type ReviewThreadViewProps } from "../PrDiffTab/ReviewThreadView";
import type { ReviewThread } from "../PrDiffTab/reviewThreads";
import type { ReviewSession } from "../PrDiffTab/useReviewSession";
import { Disclosure } from "../ui/Disclosure";
import { SegmentedControl } from "../ui/SegmentedControl";
import s from "./PrTab.module.css";
import { groupThreads, type ThreadFilter } from "./prThreads";

export interface PrThreadListProps {
	session: ReviewSession;
	viewer: string | null;
	prAuthor: string | null;
	onOpenFile?: (path: string, line: number | null) => void;
	onOpenDiff?: () => void;
	onApplySuggestion?: ReviewThreadViewProps["onApplySuggestion"];
	onSendToAgent?: ReviewThreadViewProps["onSendToAgent"];
}

/** The review threads of the PR tab: open first, resolved collapsed, filters Unresolved / Mine / All. */
export const PrThreadList: Component<PrThreadListProps> = (props) => {
	const [filter, setFilter] = createSignal<ThreadFilter>("unresolved");
	const ThreadCard = (card: { thread: ReviewThread }) => (
		<ReviewThreadView
			thread={card.thread}
			session={props.session}
			showHunk
			onOpenFile={props.onOpenFile}
			onOpenDiff={props.onOpenDiff}
			onApplySuggestion={props.onApplySuggestion}
			onSendToAgent={props.onSendToAgent}
		/>
	);
	const groups = () => groupThreads(props.session.threads(), filter(), props.viewer, props.prAuthor);
	const options = () => [
		{
			id: "unresolved" as const,
			label: `${t("prTab.filterUnresolved", "Unresolved")} ${props.session.threads().filter((x) => !x.isResolved).length}`,
		},
		{ id: "mine" as const, label: t("prTab.filterMine", "Mine") },
		{ id: "all" as const, label: `${t("prTab.filterAll", "All")} ${props.session.threads().length}` },
	];
	return (
		<div class={s.threads} data-testid="pr-tab-threads">
			<SegmentedControl
				class={s.filter}
				options={options()}
				value={filter()}
				onChange={setFilter}
				aria-label={t("prTab.threadFilter", "Thread filter")}
			/>
			<Show when={props.session.error()}>{(err) => <div class={s.error}>{err()}</div>}</Show>
			<Show
				when={groups().open.length > 0}
				fallback={
					<div class={s.muted}>
						{props.session.loading() && props.session.threads().length === 0
							? t("prTab.readingThreads", "Reading review threads…")
							: filter() === "mine"
								? t("prTab.noneWaiting", "No open thread waits on you.")
								: t("prTab.noOpenThreads", "No open threads.")}
					</div>
				}
			>
				<For each={groups().open}>{(thread) => <ThreadCard thread={thread} />}</For>
			</Show>
			<Show when={groups().resolved.length > 0}>
				<Disclosure
					class={s.resolvedGroup}
					open={filter() === "all"}
					data-testid="pr-tab-resolved"
					summary={
						<>
							{t("prTab.resolved", "Resolved")} {groups().resolved.length}
						</>
					}
				>
					<For each={groups().resolved}>{(thread) => <ThreadCard thread={thread} />}</For>
				</Disclosure>
			</Show>
		</div>
	);
};
