import { type Component, type ParentComponent, Show } from "solid-js";
import { t } from "../../i18n";
import type { WorkItemReviewFinding } from "../../types/work-items.gen";
import { cx } from "../../utils";
import { Disclosure } from "../ui/Disclosure";
import s from "./ReviewFindingView.module.css";

/**
 * The parsed index of one review comment. Every string is untrusted bot text:
 * it renders as plain text only, never as markup the app renders or executes.
 * The suggestion reaches a file only through the PR tab's explicit Apply, and
 * only while the target lines still match the review hunk (the backend refuses
 * otherwise; undo is guarded the same way). The agent prompt reaches an agent
 * only fenced as untrusted text and is never submitted.
 */
export const ReviewFindingView: Component<{ finding: WorkItemReviewFinding }> = (props) => (
	<div class={s.finding}>
		<div class={s.headline}>
			<Show when={props.finding.severity ?? props.finding.severityLabel}>
				{(label) => (
					<span
						class={cx(s.chip, props.finding.severity && s[props.finding.severity])}
						title={props.finding.severityLabel ?? undefined}
					>
						{props.finding.severity ?? label()}
					</span>
				)}
			</Show>
			<Show when={props.finding.title}>{(title) => <span class={s.title}>{title()}</span>}</Show>
			<Show when={props.finding.category}>{(category) => <span class={s.meta}>{category()}</span>}</Show>
			<Show when={props.finding.addressedIn}>
				{(sha) => (
					<span class={s.meta}>{t("reviewFinding.addressedIn", "Addressed in commit {sha}", { sha: sha() })}</span>
				)}
			</Show>
		</div>
		<Show when={props.finding.suggestion}>
			{(text) => (
				<Disclosure class={s.block} summary={t("reviewFinding.suggestion", "Suggested change")}>
					<pre>
						<code>{text()}</code>
					</pre>
				</Disclosure>
			)}
		</Show>
		<Show when={props.finding.agentPrompt}>
			{(text) => (
				<Disclosure class={s.block} summary={t("reviewFinding.agentPrompt", "Prompt for agents (untrusted)")}>
					<pre>
						<code>{text()}</code>
					</pre>
				</Disclosure>
			)}
		</Show>
	</div>
);

/** A finding with a title restates the comment it was parsed from. */
export const hidesOriginal = (finding: WorkItemReviewFinding | null | undefined): boolean => Boolean(finding?.title);

/** The raw comment body: behind a closed "Show original" when a finding restates it,
 *  fully visible otherwise. */
export const OriginalComment: ParentComponent<{ collapsed: boolean }> = (props) => (
	<Show when={props.collapsed} fallback={props.children}>
		<Disclosure class={s.block} summary={t("reviewFinding.showOriginal", "Show original")}>
			{props.children}
		</Disclosure>
	</Show>
);
