import { batch, createEffect, createSignal, type JSX, onCleanup, onMount } from "solid-js";
import { cx } from "../../utils";
import tb from "../TabBar/TabBar.module.css";
import { Button } from "../ui/Button";
import s from "./AIChatPanel.module.css";

/** The conversation tabs, with the scroll arrows and fades of the main tab bar. */
export function ChatTabStrip(props: { active: string | null | undefined; label?: string; children: JSX.Element }) {
	let tabs: HTMLDivElement | undefined;
	const [left, setLeft] = createSignal(false);
	const [right, setRight] = createSignal(false);
	const measure = () => {
		if (!tabs) return;
		const { scrollLeft, clientWidth, scrollWidth } = tabs;
		batch(() => {
			setLeft(scrollLeft > 8);
			setRight(scrollLeft + clientWidth < scrollWidth - 8);
		});
	};
	onMount(() => {
		if (!tabs || typeof ResizeObserver === "undefined") return;
		const observer = new ResizeObserver(measure);
		observer.observe(tabs);
		onCleanup(() => observer.disconnect());
	});
	createEffect(() => {
		void props.active;
		requestAnimationFrame(() => {
			tabs?.querySelector('[aria-selected="true"]')?.parentElement?.scrollIntoView?.({
				block: "nearest",
				inline: "nearest",
			});
			measure();
		});
	});
	const arrow = (side: "left" | "right") => (
		<Button
			geometry="stretch"
			variant="ghost"
			class={cx(
				tb.scrollArrow,
				side === "left" ? tb.scrollArrowLeft : tb.scrollArrowRight,
				(side === "left" ? left() : right()) && tb.visible,
			)}
			title={side === "left" ? "Scroll tabs left" : "Scroll tabs right"}
			tabIndex={-1}
			onClick={() => tabs?.scrollBy({ left: side === "left" ? -200 : 200, behavior: "smooth" })}
		>
			<svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
				<path
					d={
						side === "left"
							? "M11.354 1.646a.5.5 0 010 .708L5.707 8l5.647 5.646a.5.5 0 01-.708.708l-6-6a.5.5 0 010-.708l6-6a.5.5 0 01.708 0z"
							: "M4.646 1.646a.5.5 0 01.708 0l6 6a.5.5 0 010 .708l-6 6a.5.5 0 01-.708-.708L10.293 8 4.646 2.354a.5.5 0 010-.708z"
					}
				/>
			</svg>
		</Button>
	);
	return (
		<div class={cx(tb.scrollRegion, s.chatTabRegion)}>
			{arrow("left")}
			<div class={cx(tb.fadeGradient, tb.fadeLeft, left() && tb.visible)} />
			<div class={s.chatTabs} role="tablist" aria-label={props.label ?? "AI Chat tabs"} ref={tabs} onScroll={measure}>
				{props.children}
			</div>
			<div class={cx(tb.fadeGradient, tb.fadeRight, right() && tb.visible)} />
			{arrow("right")}
		</div>
	);
}
