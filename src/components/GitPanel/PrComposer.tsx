import { type Component, createSignal, For, Show } from "solid-js";
import { t } from "../../i18n";
import { prTabStore } from "../../stores/prTab";
import { remainingDraft } from "../../utils/remainingDraft";
import type { WorkItemPreview } from "../shared/WorkItemPreview";
import { TaskMarkdown } from "../Tasks/detail/TaskMarkdown";
import { Button } from "../ui/Button";
import { Textarea } from "../ui/Textarea";
import s from "./PrTab.module.css";
import { type ConversationView, commandToken, completions, fillCommand } from "./prConversationView";

export interface PrComposerProps {
	repoPath: string;
	prNumber: number;
	preview: WorkItemPreview;
	/** Bots and commands of this PR, for `@`/`/` completion. */
	view?: ConversationView | null;
}

/** New PR comment, pinned under the tab body. The draft and the state of its send live per PR in the store. */
export const PrComposer: Component<PrComposerProps> = (props) => {
	const [previewing, setPreviewing] = createSignal(false);
	const busy = () => prTabStore.sending(props.repoPath, props.prNumber);
	const error = () => prTabStore.sendError(props.repoPath, props.prNumber);
	const draft = () => prTabStore.draft(props.repoPath, props.prNumber);
	const setDraft = (text: string) => prTabStore.setDraft(props.repoPath, props.prNumber, text);
	const canComment = () => props.preview.offers("comment");
	const token = () => (previewing() ? null : commandToken(draft()));
	const options = () => {
		const current = token();
		return current ? completions(props.view ?? null, current) : [];
	};
	const send = async () => {
		const body = draft();
		if (!body.trim() || busy() || !canComment()) return;
		// The panel can show another PR before the request ends.
		const { repoPath, prNumber } = props;
		prTabStore.setSend(repoPath, prNumber, { busy: true });
		try {
			await props.preview.act({ kind: "comment", value: body });
			prTabStore.setSend(repoPath, prNumber, undefined);
			prTabStore.setDraft(repoPath, prNumber, remainingDraft(prTabStore.draft(repoPath, prNumber), body));
			if (props.repoPath === repoPath && props.prNumber === prNumber) setPreviewing(false);
		} catch (cause) {
			prTabStore.setSend(repoPath, prNumber, { error: cause instanceof Error ? cause.message : String(cause) });
		}
	};
	return (
		<div class={s.composer} data-testid="pr-composer">
			<Show
				when={previewing()}
				fallback={
					<Textarea
						autoGrow
						aria-label={t("prTab.comment", "Comment")}
						placeholder={t("prTab.commentPlaceholder", "Comment on this PR…")}
						value={draft()}
						disabled={!canComment()}
						onInput={(e) => setDraft(e.currentTarget.value)}
					/>
				}
			>
				<div class={s.composerPreview}>
					<TaskMarkdown content={draft() || t("prTab.nothingToPreview", "Nothing to preview")} />
				</div>
			</Show>
			<Show when={options().length > 0}>
				<div class={s.completions} data-testid="command-completions">
					<div class={s.completionsHint}>
						{t(
							"prTab.completionsHint",
							"From the bots' own comments on this PR; none are built in. Picking one only fills the box.",
						)}
					</div>
					<For each={options()}>
						{(option) => (
							<button
								type="button"
								class={s.completion}
								data-control-layout="row"
								onClick={() => setDraft(fillCommand(draft(), token() ?? "", option.command))}
							>
								<span class={s.completionCommand}>{option.command}</span>
								<span class={s.completionText}>{option.description || `@${option.bot}`}</span>
							</button>
						)}
					</For>
				</div>
			</Show>
			<Show when={error()}>
				<div class={s.error} role="alert">
					{error()}
				</div>
			</Show>
			<div class={s.composerRow}>
				<span class={s.muted}>
					{canComment() ? "" : t("prTab.connectToComment", "Connect GitHub in Tasks to comment here.")}
				</span>
				<Button
					size="compact"
					variant="ghost"
					disabled={!draft() && !previewing()}
					onClick={() => setPreviewing(!previewing())}
				>
					{previewing() ? t("prTab.edit", "Edit") : t("prTab.preview", "Preview")}
				</Button>
				<Button
					size="compact"
					variant="primary"
					disabled={busy() || !canComment() || !draft().trim()}
					onClick={() => void send()}
				>
					{busy() ? t("prTab.sending", "Sending…") : t("prTab.comment", "Comment")}
				</Button>
			</div>
		</div>
	);
};
