/** What stays in a draft after `sent` was delivered: text added during the delivery is not lost. */
export function remainingDraft(current: string, sent: string): string {
	return current.startsWith(sent) ? current.slice(sent.length).trimStart() : current;
}
