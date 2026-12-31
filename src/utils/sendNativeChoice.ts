import type { ChoicePrompt } from "../mobile/useSessions";
import { HttpRpcError } from "../transport";

export const CHOICE_CHANGED = "The question changed. Answer the new one.";
const ANSWER_IN_TERMINAL = "Answer in the terminal";

/** The identity of an open dialog, as the host compares it. The selection is not part of it. */
export function choiceSignature(prompt: ChoicePrompt | null | undefined): string | null {
	if (!prompt) return null;
	return JSON.stringify([
		prompt.dialog_id,
		prompt.title,
		prompt.selection_mode,
		prompt.dismiss_key,
		prompt.options.map((o) => [o.key, o.label]),
	]);
}

/** Whether the same dialog stays open after `key`, so no new dialog frees the buttons.
 *  Navigation only reveals native rows, and the text row of a Claude question only opens
 *  its field. The host reads the same label in `key_opens_text_row`. */
function choiceStaysOpen(prompt: ChoicePrompt | undefined, agentType: string | null | undefined, key: string): boolean {
	if (prompt?.selection_mode === "navigate-only") return key !== "↵";
	if (agentType !== "claude" || prompt?.selection_mode !== "navigate-enter") return false;
	return !!prompt.options.find((option) => option.key === key)?.label.startsWith("Type something");
}

/** Whether the tapped key alone can answer another option on a host that does not turn it
 *  into arrows. A host up to 2.1.6 does not name its dialogs, and it types the key as is. */
function oldHostMistakes(prompt: ChoicePrompt | undefined, agentType: string | null | undefined, key: string): boolean {
	if (!prompt || prompt.dialog_id) return false;
	const option = prompt.options.find((o) => o.key === key);
	if (!option) return false;
	if (agentType === "codex" && ["Other", "None of the above"].includes(option.label)) return true;
	if (agentType === "claude" && option.label === "Chat about this") return true;
	if (prompt.selection_mode === "toggle-enter") return !(Number(key) <= 9);
	if (prompt.selection_mode !== "navigate-enter") return false;
	return !["claude", "codex", "ego"].includes(agentType ?? "") || !(Number(key) <= 9);
}

/** Shared PTY dialog protocol, distinct from Compose submission and ACP interaction replies.
 *  True when the same dialog stays open, so the caller frees its buttons. */
export async function sendNativeChoice(
	write: (parts: string[], expectedChoiceSignature?: string) => Promise<void>,
	prompt: ChoicePrompt | undefined,
	agentType: string | null | undefined,
	key: string,
	onNotes?: () => void,
): Promise<boolean> {
	if (oldHostMistakes(prompt, agentType, key)) throw new Error(ANSWER_IN_TERMINAL);
	const signature = choiceSignature(prompt) ?? undefined;
	const parts: string[] = [];
	let notes = false;
	collectChoiceKeys(
		(data) => parts.push(data),
		prompt,
		agentType,
		key,
		() => {
			notes = true;
		},
	);
	if (!parts.length) return true;
	try {
		await write(parts, signature);
	} catch (error) {
		const code = error instanceof HttpRpcError ? error.detail : error instanceof Error ? error.message : error;
		// The tapped row is open already, so the host wrote nothing.
		if (code === "choice_already_open") return true;
		if (code === "choice_changed") throw new Error(CHOICE_CHANGED);
		throw error;
	}
	if (notes) onNotes?.();
	return choiceStaysOpen(prompt, agentType, key);
}

/** The keys of one answer. For a tapped option that is its key alone: the host knows
 *  which options take their key and which ones need arrows from the live selection. */
function collectChoiceKeys(
	append: (data: string) => void,
	prompt: ChoicePrompt | undefined,
	agentType: string | null | undefined,
	key: string,
	onNotes: () => void,
): void {
	if (prompt?.selection_mode === "navigate-only") {
		const controls: Record<string, string> = { "↑": "\x1b[A", "↓": "\x1b[B", "↵": "\r" };
		const data = controls[key];
		if (data) append(data);
		return;
	}
	const options = prompt?.options ?? [];
	if (prompt?.selection_mode === "toggle-enter") {
		if (key === "\r" && agentType === "claude") {
			// Down stops at Submit, so reach it without trusting the held highlight.
			for (let i = 0; i < options.length; i++) append("\x1b[B");
		}
		append(key);
		// Only a changed backend checkmark re-arms toggles.
		return;
	}
	if (prompt?.selection_mode === "navigate-enter") {
		append(key);
		return;
	}
	const label = options.find((option) => option.key === key)?.label;
	if (agentType === "codex" && (label === "Other" || label === "None of the above")) {
		append(key);
		onNotes();
		return;
	}
	append(key === "esc" ? "\x1b" : key);
	// Native Grok answers and ego approvals act on the key itself;
	// an extra Enter would submit their newly opened text composer.
	if (!prompt?.dismiss_key && agentType !== "grok" && agentType !== "ego") {
		append("\r");
	}
}
