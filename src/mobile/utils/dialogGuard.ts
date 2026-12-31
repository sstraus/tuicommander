import { createEffect, createMemo, on } from "solid-js";
import { choiceSignature } from "../../utils/sendNativeChoice";
import type { ChoicePrompt } from "../useSessions";

/** Nobody reads a new dialog and reacts to it in less time. */
const UNSEEN_MS = 250;

/** The open dialog without its check marks, which change while the person answers it. */
function dialogIdentity(prompt: ChoicePrompt | null | undefined): string | null {
	if (!prompt) return null;
	const options = prompt.options.map((option) => ({ ...option, label: option.label.replace(/^\[[^\]]?\] /, "") }));
	return choiceSignature({ ...prompt, options });
}

/** Text and presses answer the dialog that the person saw when they began. A dialog that
 *  opened a moment ago, or whose command arrived a moment ago, was not seen yet. */
export function createDialogGuard(prompt: () => ChoicePrompt | null | undefined) {
	const open = createMemo(() => dialogIdentity(prompt()));
	let before: string | null = null;
	let current: string | null = null;
	let changedAt = 0;
	createEffect(
		on(open, (now) => {
			before = current;
			current = now;
			changedAt = performance.now();
		}),
	);
	const seen = () => (performance.now() - changedAt < UNSEEN_MS ? before : current);
	let pressed: string | null | undefined;
	return {
		open,
		seen,
		press: () => {
			pressed = seen();
		},
		/** Whether the press that ends now began at another dialog. */
		stale: () => {
			const began = pressed === undefined ? seen() : pressed;
			pressed = undefined;
			return open() !== null && open() !== began;
		},
	};
}
