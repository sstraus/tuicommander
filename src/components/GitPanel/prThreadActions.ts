import { t } from "../../i18n";
import { invoke } from "../../invoke";
import { terminalsStore } from "../../stores/terminals";
import { sendTextToSession } from "../../utils/sendToActiveTerminal";
import type { ReviewThread } from "../PrDiffTab/reviewThreads";

/** `apply_review_suggestion` reply: the written range, and the lines for undo. */
interface AppliedSuggestion {
	path: string;
	startLine: number;
	endLine: number;
	previous: string[];
	applied: string[];
}

/** Guarded write of a thread's suggestion into this branch's checkout; resolves to its undo. */
export async function applyThreadSuggestion(root: string, thread: ReviewThread): Promise<() => Promise<void>> {
	const suggestion = thread.finding?.suggestion;
	if (!suggestion || thread.line === null || !thread.diffHunk || thread.isOutdated) {
		throw new Error(t("prTab.suggestionNoLines", "This thread has no current lines to apply the suggestion to."));
	}
	const applied = await invoke<AppliedSuggestion>("apply_review_suggestion", {
		edit: {
			root,
			path: thread.path,
			startLine: thread.startLine ?? thread.line,
			endLine: thread.line,
			diffHunk: thread.diffHunk,
			replacement: suggestion,
		},
	});
	return async () => {
		await invoke<AppliedSuggestion>("apply_review_suggestion", {
			edit: {
				root,
				path: applied.path,
				startLine: applied.startLine,
				endLine: applied.endLine,
				expected: applied.applied,
				replacement: applied.previous.join("\n"),
			},
		});
	};
}

/** Paste one thread, fenced as untrusted, into the focused agent. Never presses Enter. */
export async function sendThreadToAgent(thread: ReviewThread): Promise<string> {
	const active = terminalsStore.getActive();
	if (!active?.sessionId || !active.agentType) {
		throw new Error(t("prTab.noAgent", "The focused terminal is not an agent; focus an agent terminal first."));
	}
	const prompt = await invoke<string>("pr_thread_agent_prompt", { thread });
	await sendTextToSession(active.sessionId, prompt, false);
	return t("prTab.sentToAgent", "Pasted into {name}. Review it, then press Enter there.", { name: active.name });
}
