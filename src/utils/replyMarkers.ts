/** Logical-line reply grammar shared by Chat, clipboard and terminal overlays. */
import intentMarker from "../../src-tauri/crates/tuic-terminal/src/intent_marker.json";
export const AGENT_BULLETS = intentMarker.bullets;
const REPLY_BULLET_RE = new RegExp(`^[${AGENT_BULLETS}]\\s*`, "u");
export const REPLY_BULLET_BEFORE_ANSWER_RE = new RegExp(`^[\\t ${AGENT_BULLETS}]*(?=💬)`, "u");

export function stripReplyBullet(line: string): string {
	return line.trimStart().replace(REPLY_BULLET_RE, "");
}

export const ANSWER_MARKER_RE = new RegExp(intentMarker.answerPrefix);
const INTENT_TITLE_RE = new RegExp(intentMarker.title);
const INTENT_ANSWER_RE = new RegExp(intentMarker.answer);
/** Recover a missing newline only after a closed intent title, never at a
 * literal bubble in its description. Shared by terminal and Chat projection. */
export function splitIntentAnswer(body: string): { intent: string; answerStart?: number } {
	const answer = INTENT_ANSWER_RE.exec(body);
	if (!answer) return { intent: body };
	const answerStart = answer.index + answer[0].length - answer[1].length;
	const intent = body.slice(0, answerStart).trimEnd();
	return INTENT_TITLE_RE.test(intent) ? { intent, answerStart } : { intent: body };
}

export interface ChatProtocolText {
	body: string;
	intent: { text: string; title: string | null } | null;
	suggestions: string[];
}

const ACK = /^TUICommander[\t ]+v[0-9][^\s]*[\t ]+is[\t ]+connected\.[\t ]*/;
const BULLET = `(?:[${AGENT_BULLETS}][\\t ]+)?`;
const INTENT = new RegExp(`^[\\t ]*${BULLET}intent:[\\t ]+(.+)$`);
const SUGGEST = new RegExp(intentMarker.suggest);
/** In the terminal the closing bracket ends the token even if the row has a tail, as in Rust. */
const TERMINAL_SUGGEST = new RegExp(intentMarker.suggest.replace(/\[\\t \]\*\$$/, ""));

/** The bracket contents as 2 to 4 non-empty items, as Rust's `suggestion_items`. */
export function suggestionItems(inner: string): string[] | null {
	const items = inner
		.split("|")
		.map((item) => item.trim())
		.filter(Boolean);
	return items.length >= 2 && items.length <= 4 ? items : null;
}

/**
 * Whether one logical terminal line holds a suggest token that the Rust parser accepts.
 * Like `parse_clean_lines` in Rust, it drops backticks first: Claude Code shows inline
 * code with literal backticks, and the parser still turns such a list into chips.
 */
export function isTerminalSuggestLine(line: string): boolean {
	const match = TERMINAL_SUGGEST.exec(line.replaceAll("`", ""));
	return match !== null && suggestionItems(match[1]) !== null;
}

const TRAILING_SUGGEST = /[\t ]+suggest:[\t ]*\[([^[\]\r\n]*)\][\t ]*$/;
// Only consecutive parenthesized groups belong to the marker prefix.
// Prose after its title is reply text, even when that prose ends in parentheses.
const TITLE = /^([^()]+(?:\([^()]+\)[\t ]+)*)\(([^()]+)\)(.*)$/;

export function projectChatProtocolText(text: string): ChatProtocolText {
	const body: string[] = [];
	const lines = text.split(/\r?\n/);
	let lastContentIndex = lines.length - 1;
	while (lastContentIndex >= 0 && !lines[lastContentIndex].trim()) lastContentIndex -= 1;
	let intent: ChatProtocolText["intent"] = null;
	let suggestions: string[] = [];
	let fence: "`" | "~" | null = null;
	for (const [index, original] of lines.entries()) {
		const fenceMatch = /^[ \t]{0,3}(`{3,}|~{3,})/.exec(original);
		if (fenceMatch) {
			const marker = fenceMatch[1][0] as "`" | "~";
			if (!fence || fence === marker) fence = fence ? null : marker;
			body.push(original);
			continue;
		}
		if (fence) {
			body.push(original);
			continue;
		}
		if (/^(?: {4}|\t)/.test(original)) {
			body.push(original);
			continue;
		}
		// The acknowledgement can precede the first intent on the same line.
		const line = index === 0 ? original.replace(ACK, "") : original;
		const intentMatch = INTENT.exec(line);
		if (intentMatch) {
			const joined = intentMatch[1].trim();
			const split = splitIntentAnswer(joined);
			const raw = split.intent;
			const titleMatch = TITLE.exec(raw);
			// Unbalanced or nested marker parentheses have no reliable title boundary.
			if (!titleMatch && /[()]/.test(raw)) {
				body.push(line);
				continue;
			}
			const description = (titleMatch?.[1] ?? raw).trim();
			if (description.length >= 3 && description !== "...") {
				intent = { text: description, title: titleMatch?.[2].trim() || null };
				if (split.answerStart !== undefined) body.push(joined.slice(split.answerStart));
				else if (titleMatch?.[3]?.trim()) body.push(titleMatch[3].trimStart());
				continue;
			}
		}
		const standaloneSuggest = SUGGEST.exec(line);
		const suggestMatch = standaloneSuggest ?? (index === lastContentIndex ? TRAILING_SUGGEST.exec(line) : null);
		if (suggestMatch) {
			const items = suggestionItems(suggestMatch[1]);
			if (items) {
				suggestions = items;
				if (!standaloneSuggest) body.push(line.slice(0, suggestMatch.index).trimEnd());
				continue;
			}
		}
		// Blank lines stay: they separate a paragraph from the list before it. An answer marker starts
		// its own paragraph, as it starts its own row in the grid, even when no blank line precedes it.
		if (ANSWER_MARKER_RE.test(line) && body.length > 0 && body.at(-1)!.trim()) body.push("");
		body.push(line);
	}
	return { body: body.join("\n").replace(/^\n+|\n+$/g, ""), intent, suggestions };
}
