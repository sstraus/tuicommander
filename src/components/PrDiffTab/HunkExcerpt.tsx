import { type Component, createSignal, For, Show } from "solid-js";
import { t } from "../../i18n";
import { cx } from "../../utils";
import s from "./ReviewThreads.module.css";
import { HUNK_TAIL_LINES, parseHunk } from "./threadHunk";

/** The code a review thread is about: the last lines of its hunk, expandable to the whole hunk. */
export const HunkExcerpt: Component<{ hunk: string }> = (props) => {
	const [expanded, setExpanded] = createSignal(false);
	const rows = () => parseHunk(props.hunk);
	const hidden = () => Math.max(0, rows().length - HUNK_TAIL_LINES);
	const shown = () => (expanded() ? rows() : rows().slice(hidden()));
	return (
		<div class={s.hunk} data-testid="thread-hunk">
			<For each={shown()}>
				{(row) => (
					<div class={cx(s.hunkRow, row.kind === "add" && s.hunkAdd, row.kind === "del" && s.hunkDel)}>
						<span class={s.hunkNo}>{row.number ?? ""}</span>
						<span class={s.hunkMark}>{row.kind === "add" ? "+" : row.kind === "del" ? "-" : " "}</span>
						<span class={s.hunkText}>{row.text}</span>
					</div>
				)}
			</For>
			<Show when={hidden() > 0}>
				<button type="button" class={s.hunkToggle} data-control-layout="row" onClick={() => setExpanded(!expanded())}>
					{expanded()
						? t("prDiff.hunkLess", "Show fewer lines")
						: t("prDiff.hunkMore", "Show {count} more lines of context", { count: String(hidden()) })}
				</button>
			</Show>
		</div>
	);
};
