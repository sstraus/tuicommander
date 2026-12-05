import { createEffect, createSignal, For, onCleanup, Show } from "solid-js";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import type { NeutralDraft, NeutralTemplate } from "./neutralClient";
import s from "./WorkflowDesigner.module.css";

/** Opens another draft or starts a new one; the list stays out of the authoring palette. */
export function DraftSwitcher(props: {
	drafts: NeutralDraft[];
	templates: NeutralTemplate[];
	current?: NeutralDraft;
	/** Unsaved edits block every replacement of the open definition. */
	locked: boolean;
	onBlank: () => void;
	onTemplate: (template: NeutralTemplate) => void;
	onDraft: (draft: NeutralDraft) => void;
}) {
	const [open, setOpen] = createSignal(false);
	const [query, setQuery] = createSignal("");
	let root: HTMLDivElement | undefined;
	const matches = (text: string) => text.toLowerCase().includes(query().toLowerCase());
	createEffect(() => {
		if (!open()) return;
		const outside = (event: PointerEvent) => {
			if (root && !root.contains(event.target as Node)) setOpen(false);
		};
		document.addEventListener("pointerdown", outside);
		onCleanup(() => document.removeEventListener("pointerdown", outside));
	});
	function pick(action: () => void) {
		action();
		setOpen(false);
		setQuery("");
	}
	return (
		<div
			class={s.switcher}
			ref={root}
			onKeyDown={(event) => {
				if (event.key === "Escape" && open()) {
					event.stopPropagation();
					setOpen(false);
				}
			}}
		>
			<Button aria-expanded={open()} title="Open another draft or start a new one" onClick={() => setOpen(!open())}>
				Drafts
				<svg width="12" height="12" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
					<path d="M3.5 5.5l4.5 5 4.5-5z" />
				</svg>
			</Button>
			<Show when={open()}>
				<div class={s.switcherPopover} role="dialog" aria-label="Drafts and templates">
					<Input
						type="search"
						aria-label="Search drafts and templates"
						placeholder="Search drafts and templates"
						value={query()}
						onInput={(event) => setQuery(event.currentTarget.value)}
					/>
					<Show when={props.locked}>
						<p class={s.muted}>Save or discard the open changes first.</p>
					</Show>
					<h4>Drafts</h4>
					<For each={props.drafts.filter((draft) => matches(draft.name))}>
						{(draft) => (
							<button
								type="button"
								data-control-layout="row"
								class={s.draft}
								aria-label={`${draft.name} · revision ${draft.revision}`}
								aria-current={props.current?.id === draft.id && props.current.revision === draft.revision}
								disabled={props.locked}
								onClick={() => pick(() => props.onDraft(draft))}
							>
								<strong>{draft.name}</strong>
								<small>
									revision {draft.revision} ·{" "}
									{draft.latest_published_revision ? `published ${draft.latest_published_revision}` : "not published"}
								</small>
							</button>
						)}
					</For>
					<h4>New draft</h4>
					<button
						type="button"
						data-control-layout="row"
						class={s.draft}
						aria-label="New blank draft"
						disabled={props.locked}
						onClick={() => pick(props.onBlank)}
					>
						<strong>Blank</strong>
					</button>
					<For each={props.templates.filter((template) => matches(`${template.name} ${template.description}`))}>
						{(template) => (
							<button
								type="button"
								data-control-layout="row"
								class={s.draft}
								aria-label={`New from template: ${template.name}`}
								disabled={props.locked}
								onClick={() => pick(() => props.onTemplate(template))}
							>
								<strong>{template.name}</strong>
								<small>Template · {template.description}</small>
							</button>
						)}
					</For>
				</div>
			</Show>
		</div>
	);
}
