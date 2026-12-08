/** `markdown_review_changed_lines`: current-file changed ranges, with their text when short. */
export interface MarkdownReviewChanges {
	ranges: string;
	lines: Array<{ line: number; text: string }> | null;
}

const clean = (text: string) => text.replace(/[\r\n\0]/g, "");

/** The review contract shared by desktop and mobile Markdown views. */
export function buildMarkdownReviewPrompt(path: string, count: number, changes?: MarkdownReviewChanges | null): string {
	const file = clean(path);
	// Without tweak comments the agent only reads the user's answers. Short
	// changes travel in the prompt so it needs no read at all; a tweak comment
	// is resolved by editing the file, which needs a read anyway.
	if (count === 0 && changes?.lines?.length) {
		const quoted = changes.lines.map(({ line, text }) => `L${line} ${JSON.stringify(clean(text))}`).join("; ");
		return `In ${file} the changed lines now read: ${quoted}. Treat these checkbox toggles and edited text as the user's answers without re-reading the file, and leave unrelated files unchanged.`;
	}
	const noun = count === 1 ? "comment" : "comments";
	const tweaks = count > 0 ? `apply the ${count} embedded tweak review ${noun}, ` : "";
	const cleanup = count > 0 ? "remove each resolved tweak marker, and leave" : "and leave";
	const reading = changes
		? `read changed lines ${changes.ranges} with their enclosing sections`
		: "re-read the whole file";
	const answers = changes
		? "treat checkbox toggles and edited text there as the user's answers"
		: "treat every other change since your last write (checkbox toggles, edited text) as the user's answer";
	return `Open ${file}, ${reading}: ${tweaks}${answers}, ${cleanup} unrelated files unchanged.`;
}
