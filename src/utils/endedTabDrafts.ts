import { terminalsStore } from "../stores/terminals";

export interface ComposeDraft {
	text: string;
	open: boolean;
}

/** Unsent Compose text of tabs removed after an app restart, by the stable identity of the
 *  tab. In memory only: a page reload starts empty, as before. */
const drafts = new Map<string, ComposeDraft>();

/** Keep the draft of a tab that is about to end, until its agent returns in another tab. */
export function keepDraft(terminalId: string): void {
	const tab = terminalsStore.get(terminalId);
	const draft = tab?.ref?.composeDraft?.();
	if (tab?.tuicSession && draft?.text) drafts.set(tab.tuicSession, draft);
}

/** Hand the draft over once. */
export function takeDraft(tuicSession: string): ComposeDraft | undefined {
	const draft = drafts.get(tuicSession);
	drafts.delete(tuicSession);
	return draft;
}
