import { marked, type Token, type Tokens } from "marked";
import { ANSWER_MARKER_RE } from "../components/Terminal/suggestOverlay";

/** Match the rendered answer prefixes, not emoji used inside prose or fenced examples. */
export function stripAnswerMarkers(text: string): string {
	let fence: string | null = null;
	return text
		.split(/(\r?\n)/)
		.map((line) => {
			const delimiter = /^[ \t]*(`{3,}|~{3,})/.exec(line)?.[1];
			if (delimiter) {
				if (!fence) fence = delimiter;
				else if (delimiter[0] === fence[0] && delimiter.length >= fence.length && /^[ \t]*(`+|~+)[ \t]*$/.test(line))
					fence = null;
				return line;
			}
			if (fence) return line;
			const prefix = ANSWER_MARKER_RE.exec(line)?.[0];
			if (!prefix) return line;
			return prefix.slice(0, -"💬".length) + line.slice(prefix.length).replace(/^[ \t]+/, "");
		})
		.join("");
}

/** Find source offsets without confusing code, quotations or link destinations with prose. */
function chatAnswerOffsets(text: string): Set<number> {
	const offsets = new Set<number>();
	if (!text.includes("💬")) return offsets;
	// List tokens normalize indentation. Carry the original offsets through Markdown instead
	// of assuming the nested tokens still refer to contiguous slices of the source.
	let sentinel = "\uE000";
	while (text.includes(sentinel)) sentinel += "\uE000";
	const tagged = text.replaceAll(/💬/gu, (marker, offset) => `${marker}${sentinel}${offset}\uE001`);
	const marker = new RegExp(`💬${sentinel}(\\d+)\uE001`, "gu");
	function visit(tokens: Token[], prose = false): void {
		for (const token of tokens) {
			switch (token.type) {
				case "list":
					for (const item of (token as Tokens.List).items) visit(item.tokens, true);
					break;
				case "paragraph":
					visit((token as Tokens.Paragraph).tokens, true);
					break;
				case "text":
					if (prose) {
						const leaf = token as Tokens.Text;
						if (leaf.tokens) visit(leaf.tokens, true);
						else for (const match of leaf.raw.matchAll(marker)) offsets.add(Number(match[1]));
					}
					break;
				case "strong":
				case "em":
				case "del":
				case "link":
					if (prose) visit((token as Tokens.Strong).tokens, true);
			}
		}
	}
	visit(marked.lexer(tagged, { gfm: true, breaks: true }));
	return offsets;
}

export function hasChatAnswerMarker(text: string): boolean {
	return chatAnswerOffsets(text).size !== 0;
}

/** Chat consumes inline answer markers; raw terminal copy still uses prefix rules. */
export function stripChatAnswerMarkers(text: string): string {
	const offsets = chatAnswerOffsets(text);
	return text.replace(/💬[\t ]*/gu, (marker, offset) => {
		if (!offsets.has(offset)) return marker;
		return offset === 0 || /\s/u.test(text[offset - 1]) ? "" : marker.slice("💬".length);
	});
}
