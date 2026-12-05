import { createEffect, createSignal } from "solid-js";
import { Button } from "../ui/Button";
import { Textarea } from "../ui/Textarea";
import type { NeutralDefinition } from "./neutralClient";
import s from "./WorkflowDesigner.module.css";

/** Whole-definition editor; Apply sends the text to backend validation before it replaces the draft. */
export function DefinitionJson(props: {
	definition: NeutralDefinition;
	onApply: (value: unknown) => Promise<void>;
	onError: (error: string) => void;
}) {
	const pretty = () => JSON.stringify(props.definition, null, 2);
	const [text, setText] = createSignal(pretty());
	createEffect(() => setText(pretty()));
	return (
		<section class={s.jsonEditor} aria-label="Definition JSON">
			<header>
				<h4>Definition</h4>
				<span class={s.muted}>
					inputs, outputs, control, scopes and subflows · validated before it replaces the draft
				</span>
				<span class={s.spacer} />
				<Button variant="ghost" disabled={text() === pretty()} onClick={() => setText(pretty())}>
					Revert
				</Button>
				<Button
					variant="primary"
					disabled={text() === pretty()}
					onClick={() => {
						try {
							void props.onApply(JSON.parse(text()));
						} catch (cause) {
							props.onError(String(cause));
						}
					}}
				>
					Apply
				</Button>
			</header>
			<Textarea
				embedded
				rows={28}
				spellcheck={false}
				aria-label="Neutral definition JSON"
				value={text()}
				onInput={(event) => setText(event.currentTarget.value)}
			/>
		</section>
	);
}
