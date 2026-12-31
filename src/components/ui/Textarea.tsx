import { createEffect, type JSX, onCleanup, splitProps } from "solid-js";
import { cx } from "../../utils/cx";
import s from "./FormControls.module.css";

export type TextareaProps = JSX.TextareaHTMLAttributes<HTMLTextAreaElement> & {
	/** Compact content-sized editor, bounded by three shared control heights. */
	autoGrow?: boolean;
	/** One-control-height minimum for an editor whose owner manages expansion. */
	compact?: boolean;
	/** Native editor inside a composer whose shell owns its border and focus. */
	embedded?: boolean;
};

export function Textarea(props: TextareaProps) {
	const [local, rest] = splitProps(props, ["class", "classList", "autoGrow", "compact", "embedded", "ref"]);
	let element: HTMLTextAreaElement | undefined;
	const resize = () => {
		if (!element) return;
		// Avoid the native two-row intrinsic height when measuring an empty editor.
		element.style.height = "0px";
		// scrollHeight includes padding but not borders; CSS owns the min/max bounds.
		element.style.height = `${element.scrollHeight + element.offsetHeight - element.clientHeight}px`;
	};
	createEffect(() => {
		if (!local.autoGrow || !element) return;
		const node = element;
		node.addEventListener("input", resize);
		let width = node.getBoundingClientRect().width;
		let resizeFrame = 0;
		const observer = new ResizeObserver(() => {
			const next = node.getBoundingClientRect().width;
			// Height changes are ours; only width changes require a wrapping recalculation.
			if (next !== width) {
				width = next;
				// Mutating the observed height during delivery can leave another resize undelivered.
				if (!resizeFrame) {
					resizeFrame = requestAnimationFrame(() => {
						resizeFrame = 0;
						resize();
					});
				}
			}
		});
		observer.observe(node);
		onCleanup(() => {
			node.removeEventListener("input", resize);
			observer.disconnect();
			cancelAnimationFrame(resizeFrame);
			node.style.removeProperty("height");
		});
	});
	createEffect(() => {
		void props.value;
		if (local.autoGrow) resize();
	});
	return (
		<textarea
			{...rest}
			ref={(node) => {
				element = node;
				if (typeof local.ref === "function") local.ref(node);
			}}
			data-form-control={local.embedded ? undefined : true}
			class={cx(
				!local.embedded && s.control,
				!local.embedded && s.textarea,
				!local.embedded && (local.compact || local.autoGrow) && s.textareaCompact,
				!local.embedded && local.autoGrow && s.textareaAutoGrow,
				local.class,
			)}
			classList={local.classList}
		/>
	);
}
