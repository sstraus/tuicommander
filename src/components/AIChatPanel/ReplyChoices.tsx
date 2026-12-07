import { type Component, createEffect, createSignal, type JSX, onCleanup, onMount, Show } from "solid-js";
import { Button } from "../ui/Button";

/** A reply-local view over Markdown checkboxes. Never changes the transcript source. */
export const ReplyChoices: Component<{
	source: string;
	onSend?: (text: string) => void;
	children: JSX.Element;
}> = (props) => {
	let root!: HTMLDivElement;
	const [changes, setChanges] = createSignal(new Map<number, boolean>());
	const [sent, setSent] = createSignal(false);
	const initial = new Map<number, boolean>();
	const boxes = () =>
		[...root.querySelectorAll<HTMLInputElement>('input[type="checkbox"][data-source-line]')].filter(
			(box) => box.dataset.sourceCol === undefined,
		);
	function sync() {
		for (const box of boxes()) {
			if (!initial.has(Number(box.dataset.sourceLine))) initial.set(Number(box.dataset.sourceLine), box.checked);
			box.disabled = !props.onSend || sent();
			const checked = changes().get(Number(box.dataset.sourceLine));
			if (checked !== undefined) box.checked = checked;
			box.indeterminate = false;
		}
	}
	createEffect(() => {
		props.source;
		changes();
		sent();
		props.onSend;
		queueMicrotask(sync);
	});
	onMount(() => {
		// Capture before ContentRenderer's file-editing tri-state handler. Here the
		// browser owns the binary toggle; its source-line metadata identifies it.
		const click = (event: MouseEvent) => {
			const box = event.target;
			if (!(box instanceof HTMLInputElement) || box.type !== "checkbox" || box.dataset.sourceLine === undefined) return;
			if (box.dataset.sourceCol !== undefined) return;
			event.stopPropagation();
			if (!props.onSend || sent()) return;
			setChanges((current) => new Map(current).set(Number(box.dataset.sourceLine), box.checked));
		};
		root.addEventListener("click", click, true);
		const observer = new MutationObserver(sync);
		observer.observe(root, { childList: true, subtree: true });
		sync();
		onCleanup(() => {
			root.removeEventListener("click", click, true);
			observer.disconnect();
		});
	});
	function send() {
		if (!props.onSend || sent() || !changes().size) return;
		const lines = props.source.split("\n");
		const choices = [...initial]
			.sort(([a], [b]) => a - b)
			.map(([line, checked]) => lines[line].replace(/\[[ xX~]\]/, (changes().get(line) ?? checked) ? "[x]" : "[ ]"));
		setSent(true);
		props.onSend(`Choices:\n${choices.join("\n")}`);
	}
	return (
		<div ref={root}>
			{props.children}
			<Show when={props.onSend && changes().size > 0}>
				<Button type="button" disabled={sent()} onClick={send}>
					Send choices
				</Button>
			</Show>
		</div>
	);
};
