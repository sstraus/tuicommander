import type { AcpTranscriptEntry, AcpUserImage } from "../../stores/acpTranscript";
import type { AcpClientEvent } from "../../types/acp";

export interface ChatPromptReceipt {
	localId: number;
	queued?: boolean;
	idempotencyKey: string;
	text: string;
	images: AcpUserImage[];
	files: { name: string; path: string }[];
	dispatch?: symbol;
	priorUsers?: ReadonlySet<string>;
	messageId?: string;
	unconfirmed?: boolean;
	correction: boolean;
	acceptedDuringTurn?: boolean;
	failed: boolean;
	failure?: string;
}
export function chatUserIdentity(entry: AcpTranscriptEntry): string {
	return entry.messageId ? `message:${entry.messageId}` : `row:${entry.id}`;
}
export function awaitsPromptAdmission(prompt: ChatPromptReceipt): boolean {
	return !!prompt.dispatch && !prompt.failed && !prompt.unconfirmed && !prompt.messageId;
}
/** Keep accepted identities available to the projection while another submission waits. */
export function canRetireChatReceipt(
	prompt: ChatPromptReceipt,
	local: ChatPromptReceipt[],
	isCommitted: (messageId: string) => boolean,
): boolean {
	return !!prompt.messageId && !local.some(awaitsPromptAdmission) && isCommitted(prompt.messageId);
}
export type PromptOutcome = Extract<AcpClientEvent, { kind: "promptAccepted" | "promptRefused" | "turnFailed" }>;
export function settleChatReceipt<T extends ChatPromptReceipt>(prompt: T, event: PromptOutcome): T {
	if (prompt.messageId || prompt.idempotencyKey !== event.idempotencyKey) return prompt;
	// Internal Error can mean a lost reply, not proof of refusal before insertion.
	return event.kind === "promptAccepted"
		? {
				...prompt,
				messageId: event.messageId,
				acceptedDuringTurn: event.duringTurn,
				failed: false,
				failure: undefined,
				unconfirmed: false,
				dispatch: undefined,
			}
		: prompt.correction && (event.code == null || event.code === -32603)
			? { ...prompt, unconfirmed: true, failure: event.message }
			: { ...prompt, failed: true, failure: event.message };
}
/** Local receipt identity survives until the exact native user message owns its row. */
export function createChatReceiptProjection() {
	const receiptRows = new WeakMap<ChatPromptReceipt, AcpTranscriptEntry>();
	return (
		recorded: AcpTranscriptEntry[],
		local: ChatPromptReceipt[],
		retry: (id: number) => void,
		dismiss: (id: number) => void,
	): AcpTranscriptEntry[] => {
		const waiting = local.filter(awaitsPromptAdmission);
		const known = new Set(local.flatMap((prompt) => (prompt.messageId ? [prompt.messageId] : [])));
		// An echo has no submission key. Delay only newly seen user rows while they
		// might be ours; the actual transcript is untouched and releases on timeout.
		const visible = waiting.length
			? recorded.filter(
					(entry) =>
						entry.kind !== "user" ||
						(entry.messageId && known.has(entry.messageId)) ||
						waiting.every((prompt) => prompt.priorUsers?.has(chatUserIdentity(entry))),
				)
			: recorded;
		const committed = new Set(
			recorded.flatMap((entry) => (entry.kind === "user" && entry.messageId ? [entry.messageId] : [])),
		);
		const rows: AcpTranscriptEntry[] = [];
		for (const prompt of local) {
			if (prompt.queued) continue;
			if (prompt.messageId && committed.has(prompt.messageId)) continue;
			let row = receiptRows.get(prompt);
			if (!row) {
				row = {
					id: `submission-${prompt.idempotencyKey}`,
					kind: "user",
					text: prompt.text || (prompt.files.length && !prompt.images.length ? "Attachment" : ""),
					images: prompt.images.map(({ mimeType, data }) => ({ mimeType, data })),
					messageId: prompt.messageId,
					acceptedDuringTurn: prompt.acceptedDuringTurn,
					delivery: {
						correction: prompt.correction,
						state: prompt.messageId
							? "confirmed"
							: prompt.failed
								? "failed"
								: prompt.unconfirmed
									? "uncertain"
									: "sending",
						failure: prompt.failure,
						files: prompt.files.map((file) => file.name),
						retry: () => void retry(prompt.localId),
						dismiss: () => dismiss(prompt.localId),
					},
				};
				receiptRows.set(prompt, row);
			}
			rows.push(row);
		}
		return [...visible, ...rows];
	};
}
