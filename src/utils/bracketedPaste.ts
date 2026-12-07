const PASTE_START = "\x1b[200~";
const PASTE_END = "\x1b[201~";

/** Remove every `ESC[201~`, including one that removing another would assemble. */
function stripPasteEnd(text: string): string {
	let out = text;
	for (let prev = ""; prev !== out; ) {
		prev = out;
		out = out.replaceAll(PASTE_END, "");
	}
	return out;
}

/**
 * Text to write to a PTY for a paste. With bracketed paste on, an `ESC[201~`
 * inside the text would end the paste early and run the rest as typed input,
 * so it is stripped before the text is wrapped.
 */
export function pasteToPty(text: string, bracketed: boolean | undefined): string {
	return bracketed ? `${PASTE_START}${stripPasteEnd(text)}${PASTE_END}` : text;
}
