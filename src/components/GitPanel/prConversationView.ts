/** `pr_conversation_view` reply (backend `pr_conversation.rs`). Bot text is untrusted: shown as plain text only. */
export interface BotCommand {
	bot: string;
	command: string;
	description: string;
}

export interface ConversationView {
	bots: string[];
	commands: BotCommand[];
	addressed: { commentId: string; bot: string; author: string; createdAt: string }[];
	replies: { replyId: string; commandId: string; matched: "quote" | "order"; asks: boolean }[];
}

/** How long a command waits for its bot before the tab stops re-reading. */
export const PENDING_LIMIT_MS = 10 * 60_000;

/** Commands the viewer sent that no bot reply answers yet, younger than the limit. */
export function pendingCommands(
	view: ConversationView | null,
	viewer: string | null,
	now: number,
): ConversationView["addressed"] {
	if (!view || !viewer) return [];
	return view.addressed.filter(
		(entry) =>
			entry.author === viewer &&
			now - Date.parse(entry.createdAt) < PENDING_LIMIT_MS &&
			!view.replies.some((reply) => reply.commandId === entry.commentId),
	);
}

/** The command being typed on the last line of the draft: from its last `@` or `/` that starts a word. */
export function commandToken(draft: string): string | null {
	const line = draft.slice(draft.lastIndexOf("\n") + 1);
	let start = -1;
	for (const match of line.matchAll(/(?:^|\s)[@/]/g)) start = match.index + match[0].length - 1;
	if (start < 0) return null;
	const token = line.slice(start);
	return token.length <= 60 ? token : null;
}

/** Completions for `token`: the advertised commands, then bare mentions of the bots on this PR. */
export function completions(view: ConversationView | null, token: string): BotCommand[] {
	if (!view) return [];
	const lower = token.toLowerCase();
	const mentions = view.bots
		.filter((bot) => !view.commands.some((c) => c.bot === bot && c.command === `@${bot}`))
		.map((bot) => ({ bot, command: `@${bot}`, description: "" }));
	return [...view.commands, ...mentions].filter((c) => c.command.toLowerCase().startsWith(lower)).slice(0, 12);
}

/** Replace the token at the end of `draft` with `command` and a trailing space. Never sends anything. */
export function fillCommand(draft: string, token: string, command: string): string {
	return `${draft.slice(0, draft.length - token.length)}${command} `;
}
