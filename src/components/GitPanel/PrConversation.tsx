import { type Component, createEffect, createSignal, For, type JSX, onCleanup, Show } from "solid-js";
import { t } from "../../i18n";
import { invoke } from "../../invoke";
import type { WorkItemComment, WorkItemCommentEntry } from "../../types/work-items.gen";
import { cx } from "../../utils";
import type { WorkItemPreview } from "../shared/WorkItemPreview";
import ps from "../shared/WorkItemPreview.module.css";
import { isNewSince } from "../shared/workItemVisit";
import { TaskComment } from "../Tasks/detail/TaskComment";
import { TaskMarkdown } from "../Tasks/detail/TaskMarkdown";
import { Disclosure } from "../ui/Disclosure";
import { SegmentedControl } from "../ui/SegmentedControl";
import s from "./PrTab.module.css";
import { type ConversationView, pendingCommands } from "./prConversationView";

/** Re-read cadence and limit while a command waits for its bot. */
export const PENDING_POLL_MS = 15_000;

export interface PrConversationProps {
	repoPath: string;
	preview: WorkItemPreview;
	view: ConversationView | null;
	viewer: string | null;
	newSince: number | null;
	onOpenAll: () => void;
}

/** Top-level comments and review summaries; review threads have their own section. */
export const isConversation = (entry: WorkItemCommentEntry) =>
	entry.kind === "normal" || entry.kind === "review_summary";

export const entryComment = (entry: WorkItemCommentEntry): WorkItemComment | null =>
	entry.kind === "normal" ? entry.value : entry.kind === "review_summary" ? entry.value.comment : null;

/** First non-empty line of an untrusted body as plain text, for a collapsed card. */
function firstLine(body: string): string {
	const plain = (line: string) =>
		line
			.replace(/<[^>]*>/g, "")
			.replace(/[#*_`>]/g, "")
			.trim();
	return plain(body.split("\n").find((line) => plain(line)) ?? "").slice(0, 120);
}

/**
 * The PR conversation, oldest first, with a divider at the first comment that is new
 * since the last visit. Bot replies sit under the command that addressed them
 * ("grouped" when only time order links them); Flat shows the plain order.
 */
export const PrConversation: Component<PrConversationProps> = (props) => {
	const [layout, setLayout] = createSignal<"grouped" | "flat">("grouped");
	const [now, setNow] = createSignal(Date.now());
	const [notes, setNotes] = createSignal<Record<string, { text: string; error?: boolean }>>({});
	const note = (id: string, value: { text: string; error?: boolean } | null) =>
		setNotes((all) => {
			const next = { ...all };
			if (value) next[id] = value;
			else delete next[id];
			return next;
		});

	const entries = () => {
		const value = props.preview.result();
		const list = value && "detail" in value ? value.detail.comments.entries.filter(isConversation) : [];
		return list.toSorted(
			(a, b) => Date.parse(entryComment(a)?.createdAt ?? "") - Date.parse(entryComment(b)?.createdAt ?? ""),
		);
	};
	const repliesOf = (commandId: string) => props.view?.replies.filter((r) => r.commandId === commandId) ?? [];
	const isReply = (id: string) => layout() === "grouped" && !!props.view?.replies.some((r) => r.replyId === id);
	const byId = (id: string) => entries().find((e) => entryComment(e)?.id === id);
	const topLevel = () => entries().filter((e) => !isReply(entryComment(e)?.id ?? ""));
	const firstNew = () => topLevel().findIndex((e) => isNewSince(entryComment(e)?.createdAt ?? "", props.newSince));
	const pending = () => pendingCommands(props.view, props.viewer, now());

	// While a command waits for its bot, re-read the conversation every 15 s; the
	// 60 s poller does not read comments. pendingCommands drops a command after 10 min.
	createEffect(() => {
		if (pending().length === 0) return;
		const timer = setInterval(() => {
			setNow(Date.now());
			props.preview.reload();
		}, PENDING_POLL_MS);
		onCleanup(() => clearInterval(timer));
	});

	const toggleCheckbox = async (comment: WorkItemComment, line: number) => {
		note(comment.id, { text: t("prTab.saving", "Saving…") });
		try {
			await invoke<string>("toggle_pr_comment_checkbox", {
				toggle: { repoPath: props.repoPath, commentId: comment.id, expectedBody: comment.body, line },
			});
			note(comment.id, { text: t("prTab.tickedByYou", "Ticked by you; the bot reacts on its own schedule.") });
			props.preview.reload();
		} catch (e) {
			note(comment.id, { text: e instanceof Error ? e.message : String(e), error: true });
		}
	};

	const render = (entry: WorkItemCommentEntry): JSX.Element => {
		const comment = entryComment(entry);
		const botComment = entry.kind === "normal" && entry.value.author.bot ? entry.value : null;
		return (
			<>
				<Show when={comment && isNewSince(comment.createdAt, props.newSince)}>
					<span class={s.newMark}>{t("preview.new", "New")}</span>
				</Show>
				<Show when={botComment} fallback={<TaskComment entry={entry} />}>
					{(bot) => (
						<Disclosure
							class={s.botCard}
							data-testid="bot-card"
							summary={
								<>
									<strong>{bot().author.name}</strong>
									<span class={s.botTag}>{t("preview.bot", "bot")}</span>
									<span class={s.botFirstLine}>{firstLine(bot().body)}</span>
								</>
							}
						>
							<TaskMarkdown content={bot().body} onCheckboxToggle={(line) => void toggleCheckbox(bot(), line)} />
						</Disclosure>
					)}
				</Show>
				<Show when={comment && notes()[comment.id]}>
					{(n) => <div class={cx(s.note, n().error && s.error)}>{n().text}</div>}
				</Show>
			</>
		);
	};

	return (
		<div class={cx(ps.comments, s.conversation)} data-compact>
			<Show when={(props.view?.replies.length ?? 0) > 0}>
				<SegmentedControl
					class={s.filter}
					options={[
						{ id: "grouped" as const, label: t("prTab.grouped", "Grouped") },
						{ id: "flat" as const, label: t("prTab.flat", "Oldest first") },
					]}
					value={layout()}
					onChange={setLayout}
					aria-label={t("prTab.conversationLayout", "Conversation layout")}
				/>
			</Show>
			<Show
				when={topLevel().length > 0}
				fallback={<div class={s.muted}>{t("prTab.noConversation", "No comments yet.")}</div>}
			>
				<For each={topLevel()}>
					{(entry, index) => {
						const id = () => entryComment(entry)?.id ?? "";
						return (
							<div class={ps.entry} data-comment-id={id()}>
								<Show when={index() === firstNew()}>
									<div class={s.newDivider} data-testid="new-since-divider">
										{t("preview.newSinceVisit", "New since your last visit")}
									</div>
								</Show>
								{render(entry)}
								<Show
									when={
										layout() === "grouped" &&
										(repliesOf(id()).length > 0 || pending().some((p) => p.commentId === id()))
									}
								>
									<div class={s.replies} data-testid="bot-replies">
										<For each={repliesOf(id())}>
											{(link) => (
												<Show when={byId(link.replyId)}>
													{(reply) => (
														<div class={s.reply}>
															<Show when={link.asks}>
																<span class={s.asks}>{t("prTab.asksYou", "asks you")}</span>
															</Show>
															{render(reply())}
														</div>
													)}
												</Show>
											)}
										</For>
										<Show when={repliesOf(id()).some((r) => r.matched === "order")}>
											<div class={s.muted}>
												{t("prTab.groupedHint", "Grouped: same bot, after the command, before its next command.")}
											</div>
										</Show>
										<For each={pending().filter((p) => p.commentId === id())}>
											{(wait) => (
												<div class={s.pending} data-testid="bot-pending">
													{t("prTab.waitingForBot", "Waiting for @{bot}… checking every 15 s, gives up after 10 min", {
														bot: wait.bot,
													})}
												</div>
											)}
										</For>
									</div>
								</Show>
							</div>
						);
					}}
				</For>
			</Show>
			<button type="button" class={ps.openAll} data-control-layout="row" onClick={props.onOpenAll}>
				{t("preview.openAll", "Open the conversation in Tasks ↗")}
			</button>
		</div>
	);
};
