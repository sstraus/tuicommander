import { type Component, createSignal, For, Show } from "solid-js";
import { t } from "../../i18n";
import { cx } from "../../utils";
import { hidesOriginal, OriginalComment, ReviewFindingView } from "../shared/ReviewFindingView";
import { TaskMarkdown } from "../Tasks/detail/TaskMarkdown";
import { Button } from "../ui/Button";
import { Textarea } from "../ui/Textarea";
import { HunkExcerpt } from "./HunkExcerpt";
import s from "./ReviewThreads.module.css";
import type { ReviewThread } from "./reviewThreads";
import type { ReviewSession } from "./useReviewSession";

export interface ReviewThreadViewProps {
	thread: ReviewThread;
	session: ReviewSession;
	/** Show the code excerpt from the thread's hunk (the PR tab; the diff tab shows the code itself). */
	showHunk?: boolean;
	/** Open the file at the thread's line in the editor. */
	onOpenFile?: (path: string, line: number | null) => void;
	/** Open the PR diff tab. */
	onOpenDiff?: () => void;
	/** Write the thread's suggested change to the checkout; resolves to an undo, or rejects with the refusal. */
	onApplySuggestion?: (thread: ReviewThread) => Promise<() => Promise<void>>;
	/** Paste the thread as untrusted prompt text into the focused agent; resolves to a status line. */
	onSendToAgent?: (thread: ReviewThread) => Promise<string>;
}

/** One GitHub review thread: replies, resolve/unresolve, reply box. State changes only after the backend confirms. */
export const ReviewThreadView: Component<ReviewThreadViewProps> = (props) => {
	const [draft, setDraft] = createSignal("");
	const [note, setNote] = createSignal<{ text: string; error?: boolean } | null>(null);
	const [undo, setUndo] = createSignal<(() => Promise<void>) | null>(null);
	const failed = (e: unknown) => setNote({ text: e instanceof Error ? e.message : String(e), error: true });
	const apply = async () => {
		if (!props.onApplySuggestion) return;
		try {
			const revert = await props.onApplySuggestion(props.thread);
			setUndo(() => revert);
			setNote({ text: t("prDiff.suggestionApplied", "Suggestion applied to the file.") });
		} catch (e) {
			failed(e);
		}
	};
	const revert = async () => {
		const run = undo();
		if (!run) return;
		try {
			await run();
			setUndo(null);
			setNote({ text: t("prDiff.suggestionUndone", "Suggestion undone.") });
		} catch (e) {
			failed(e);
		}
	};
	const sendToAgent = async () => {
		if (!props.onSendToAgent) return;
		try {
			setNote({ text: await props.onSendToAgent(props.thread) });
		} catch (e) {
			failed(e);
		}
	};
	const busy = () => props.session.busyThreads().has(props.thread.id);
	const line = () => props.thread.line ?? props.thread.originalLine;
	const reply = async () => {
		const body = draft().trim();
		if (!body) return;
		if (await props.session.reply(props.thread.id, body)) setDraft("");
	};
	return (
		<section
			class={cx(s.thread, props.thread.isResolved && s.resolved, props.thread.isOutdated && s.outdated)}
			aria-label={t("prDiff.thread", "Review thread")}
			data-thread-id={props.thread.id}
		>
			<header class={s.threadHeader}>
				<span class={s.threadPath}>
					{props.thread.path}
					{line() !== null ? `:${line()}` : ""}
				</span>
				<Show when={props.thread.isOutdated}>
					<span class={cx(s.badge, s.badgeOutdated)}>{t("prDiff.outdated", "Outdated")}</span>
				</Show>
				<span class={cx(s.badge, props.thread.isResolved ? s.badgeResolved : s.badgeOpen)}>
					{props.thread.isResolved ? t("prDiff.resolved", "Resolved") : t("prDiff.open", "Open")}
				</span>
				<Show when={props.onOpenFile || props.onOpenDiff}>
					<span class={s.threadTools}>
						<Show when={props.onOpenFile}>
							<Button
								type="button"
								size="compact"
								variant="ghost"
								title={t("prDiff.openInEditor", "Open in editor")}
								onClick={() => props.onOpenFile?.(props.thread.path, line())}
							>
								{t("prDiff.openInEditor", "Open in editor")}
							</Button>
						</Show>
						<Show when={props.onOpenDiff}>
							<Button
								type="button"
								size="compact"
								variant="ghost"
								title={t("prDiff.openDiff", "Open the PR diff")}
								onClick={() => props.onOpenDiff?.()}
							>
								{t("prDiff.diff", "Diff")}
							</Button>
						</Show>
					</span>
				</Show>
				<Button
					type="button"
					size="compact"
					disabled={busy()}
					onClick={() => void props.session.setResolved(props.thread.id, !props.thread.isResolved)}
				>
					{props.thread.isResolved ? t("prDiff.unresolve", "Unresolve") : t("prDiff.resolve", "Resolve")}
				</Button>
			</header>
			<Show when={props.showHunk && props.thread.diffHunk}>{(hunk) => <HunkExcerpt hunk={hunk()} />}</Show>
			<Show when={props.thread.finding}>{(finding) => <ReviewFindingView finding={finding()} />}</Show>
			<Show when={note()}>
				{(n) => (
					<p class={n().error ? s.alert : s.note} role="status">
						{n().text}
					</p>
				)}
			</Show>
			<For each={props.thread.comments.nodes}>
				{(comment, index) => (
					<article class={s.comment}>
						<header class={s.commentHeader}>
							<strong>{comment.author?.login ?? t("prDiff.ghost", "ghost")}</strong>
							<Show when={comment.author?.bot}>
								<span class={cx(s.badge, s.badgeBot)}>{t("prDiff.bot", "bot")}</span>
							</Show>
							<time dateTime={comment.createdAt}>{new Date(comment.createdAt).toLocaleString()}</time>
						</header>
						<OriginalComment collapsed={index() === 0 && hidesOriginal(props.thread.finding)}>
							<TaskMarkdown content={comment.body} />
						</OriginalComment>
					</article>
				)}
			</For>
			<Show when={props.thread.comments.pageInfo.hasNextPage}>
				<Button
					type="button"
					size="compact"
					disabled={busy()}
					onClick={() => void props.session.loadMoreComments(props.thread.id)}
				>
					{t("prDiff.moreReplies", "Load more replies")}
				</Button>
			</Show>
			<Show when={props.onApplySuggestion && props.thread.finding?.suggestion && !props.thread.isResolved}>
				<div class={s.row}>
					<Show
						when={undo()}
						fallback={
							<Button
								type="button"
								size="compact"
								disabled={props.thread.isOutdated || props.thread.line === null}
								title={
									props.thread.isOutdated
										? t("prDiff.suggestionOutdated", "The thread is outdated: its lines moved")
										: t("prDiff.applySuggestionHint", "Write it to the file when the lines still match the review")
								}
								onClick={() => void apply()}
							>
								{t("prDiff.applySuggestion", "Apply suggestion")}
							</Button>
						}
					>
						<Button type="button" size="compact" onClick={() => void revert()}>
							{t("prDiff.undoSuggestion", "Undo")}
						</Button>
					</Show>
				</div>
			</Show>
			<div class={s.composer}>
				<Textarea
					autoGrow
					aria-label={t("prDiff.replyLabel", "Reply")}
					placeholder={t("prDiff.replyPlaceholder", "Reply…")}
					value={draft()}
					readOnly={busy()}
					onInput={(e) => setDraft(e.currentTarget.value)}
				/>
				<div class={s.row}>
					<Show when={props.onSendToAgent}>
						<Button
							type="button"
							size="compact"
							title={t(
								"prDiff.sendToAgentHint",
								"Paste this thread into the focused agent as untrusted text, without Enter",
							)}
							onClick={() => void sendToAgent()}
						>
							{t("prDiff.sendToAgent", "Agent")}
						</Button>
					</Show>
					<Button
						type="button"
						size="compact"
						variant="primary"
						disabled={busy() || !draft().trim()}
						onClick={() => void reply()}
					>
						{t("prDiff.reply", "Reply")}
					</Button>
				</div>
			</div>
		</section>
	);
};
