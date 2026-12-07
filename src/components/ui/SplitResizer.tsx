import type { Component } from "solid-js";
import { uiStore } from "../../stores/ui";
import s from "./SplitResizer.module.css";

export interface SplitResizerProps {
	/** Key of the saved width in the UI preferences. */
	splitId: string;
	/** The pane to the right of the divider; its width is what the divider sets. */
	pane: () => HTMLElement | undefined;
	label: string;
	/** id of the pane, for aria-controls. */
	controls?: string;
	/** Narrowest pane in px (default 240). */
	min?: number;
	/** Widest pane as a share of the parent's width (default 0.6). */
	maxShare?: number;
}

const KEY_STEP = 24;

/**
 * Vertical divider of a list/detail split. Dragging or the arrow keys resize the pane
 * on its right; the width is saved in the UI preferences when the gesture ends, so the
 * split opens at the last width. The consumer reads `uiStore.getSplitWidth(splitId)`.
 */
export const SplitResizer: Component<SplitResizerProps> = (props) => {
	let drag: { pointerId: number; x: number; width: number } | undefined;

	const resize = (width: number) => {
		const pane = props.pane();
		const parent = pane?.parentElement?.clientWidth ?? 0;
		const min = props.min ?? 240;
		const max = Math.max(min, parent * (props.maxShare ?? 0.6));
		uiStore.setSplitWidth(props.splitId, Math.max(min, Math.min(max, width)));
	};

	return (
		<div
			class={s.resizer}
			role="separator"
			tabIndex={0}
			aria-label={props.label}
			aria-orientation="vertical"
			aria-controls={props.controls}
			onPointerDown={(event) => {
				const pane = props.pane();
				if (event.button !== 0 || drag || !pane) return;
				event.currentTarget.setPointerCapture(event.pointerId);
				drag = { pointerId: event.pointerId, x: event.clientX, width: pane.offsetWidth };
			}}
			onPointerMove={(event) => {
				if (drag?.pointerId === event.pointerId) resize(drag.width + drag.x - event.clientX);
			}}
			onLostPointerCapture={() => {
				if (!drag) return;
				drag = undefined;
				uiStore.persistUIPrefs();
			}}
			onKeyDown={(event) => {
				const pane = props.pane();
				if (!pane || (event.key !== "ArrowLeft" && event.key !== "ArrowRight")) return;
				event.preventDefault();
				resize(pane.offsetWidth + (event.key === "ArrowLeft" ? KEY_STEP : -KEY_STEP));
				uiStore.persistUIPrefs();
			}}
		/>
	);
};
