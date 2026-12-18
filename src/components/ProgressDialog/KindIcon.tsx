import type { Component } from "solid-js";
import type { ProgressKind } from "../../stores/progress";
import s from "./ProgressDialog.module.css";

const KIND_ICON: Record<ProgressKind, string> = {
	// A check, a warning triangle and a small arrow. Monochrome paths, never emoji.
	done: "M20 6 9 17l-5-5",
	blocked: "M12 9v4m0 4h.01M10.3 3.9 1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z",
	intent: "M5 12h14m-6-6 6 6-6 6",
	// A fork into two branches, and a speech bubble.
	delegated: "M6 3v6a6 6 0 0 0 6 6h6m-4-4 4 4-4 4M6 21V9",
	message: "M4 5h16v11H8l-4 4z",
	// A question mark in a circle, and a reply arrow.
	question: "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20zm-2.9-13a3 3 0 0 1 5.8 1c0 2-3 3-3 3m.1 4h.01",
	answer: "M9 17 4 12l5-5m-5 5h12a4 4 0 0 1 4 4v2",
};

/** The kind glyph in its tinted square; the tint comes from the row's `data-kind`. */
export const KindIcon: Component<{ kind: ProgressKind }> = (props) => (
	<span class={s.icon} aria-hidden="true">
		<svg
			width="13"
			height="13"
			viewBox="0 0 24 24"
			fill="none"
			stroke="currentColor"
			stroke-width="2"
			stroke-linecap="round"
			stroke-linejoin="round"
		>
			<path d={KIND_ICON[props.kind]} />
		</svg>
	</span>
);
