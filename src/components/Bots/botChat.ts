import { batch, createSignal, onCleanup } from "solid-js";
import { t } from "../../i18n";
import { invoke } from "../../invoke";
import { createAcpTranscript } from "../../stores/acpTranscript";
import { appLogger } from "../../stores/appLogger";
import { toastsStore } from "../../stores/toasts";
import type { AcpAttachmentSnapshot, AcpCompactReceipt, AcpConnectionSnapshot, AcpStreamFrame } from "../../types/acp";
import { randomUuid } from "../../utils/randomId";
import { createChatQueue } from "../shared/chatQueue";
import {
	type ChatPromptReceipt,
	canRetireChatReceipt,
	chatUserIdentity,
	settleChatReceipt,
} from "../shared/chatReceipts";
import { createChatSendPort } from "../shared/chatSendPort";
import { compactFailure } from "../shared/compactCommand";

interface Section {
	key: string;
	sessionId: string;
	items: { kind: string; frame?: AcpStreamFrame }[];
}
interface BotReceipt extends ChatPromptReceipt {
	botId: string;
	steerTurnId?: string;
}

/** Sends one message, or replaces the turn `steerTurnId` with it. */
type Submit = (receipt: {
	botId: string;
	text: string;
	idempotencyKey: string;
	steerTurnId?: string;
}) => Promise<unknown>;
const submitToBot: Submit = ({ botId, ...work }) => invoke("bot_submit", { id: botId, ...work });

/** Bot transport adapter; shared ACP port and receipts own sending presentation. */
export function createBotChat(options: {
	selected: () => string;
	blocked: (botId: string) => boolean;
	sections: () => Section[];
	reload: () => Promise<unknown>;
	/** Replaces the main conversation as the receiver; `botId` then names that receiver. */
	submit?: Submit;
	failureText: (failure: unknown) => string;
	setError: (message: string) => void;
}) {
	const submit = options.submit ?? submitToBot;
	const [receipts, setReceipts] = createSignal<BotReceipt[]>([]);
	const [owners, setOwners] = createSignal<
		Record<
			string,
			| {
					connectionId: string;
					sessionId: string;
					attachment: AcpAttachmentSnapshot;
					capabilities: AcpConnectionSnapshot["capabilities"];
					sections: Section[];
			  }
			| undefined
		>
	>({});
	const ownerAttachment = (botId: string) => owners()[botId]?.attachment;
	const timers = new Map<number, ReturnType<typeof setTimeout>>();
	/** No view shows the message any more. Its own group stops the store from joining two notices
	 * into one, which would keep only the last text. */
	const reportLost = ({ text, idempotencyKey }: BotReceipt) =>
		toastsStore.add(
			t("bots.queuedNotDelivered", "Queued bot message not delivered"),
			text,
			"error",
			undefined,
			undefined,
			undefined,
			undefined,
			undefined,
			undefined,
			{ dismissGroup: idempotencyKey },
		);
	let nextId = 0;
	onCleanup(() => {
		for (const timer of timers.values()) clearTimeout(timer);
		const queued = receipts().filter((receipt) => receipt.queued);
		// One at a time: concurrent requests can reach the bot in another order.
		void (async () => {
			for (const receipt of queued)
				await submit({
					botId: receipt.botId,
					text: receipt.text,
					idempotencyKey: receipt.idempotencyKey,
				}).catch((failure) => {
					appLogger.error("app", "Cannot hand queued bot message to the running bot", failure);
					reportLost(receipt);
				});
		})();
	});
	const attachment = () => ownerAttachment(options.selected());
	const busy = () => attachment()?.state === "prompting" || attachment()?.state === "cancelling";
	const canSteer = () => attachment()?.state === "prompting" && attachment()?.activeTurn?.state === "running";
	const local = () => receipts().filter((receipt) => receipt.botId === options.selected());
	const update = (id: number, patch: Partial<BotReceipt>) =>
		setReceipts((all) => all.map((receipt) => (receipt.localId === id ? { ...receipt, ...patch } : receipt)));
	const observeReceipts = (botId: string, sections: Section[]) => {
		if (!receipts().some((receipt) => receipt.botId === botId)) return;
		for (const section of sections)
			for (const item of section.items) {
				if (item.kind !== "event" || !item.frame || item.frame.kind !== "event") continue;
				const event = item.frame.event;
				if (event.kind !== "promptAccepted" && event.kind !== "promptRefused" && event.kind !== "turnFailed") continue;
				setReceipts((all) =>
					all.map((receipt) => {
						if (receipt.botId !== botId) return receipt;
						const settled = settleChatReceipt(receipt, event);
						if (settled !== receipt) {
							clearTimeout(timers.get(receipt.localId));
							timers.delete(receipt.localId);
						}
						return settled;
					}),
				);
			}
		const committed = new Set<string>();
		for (const section of sections)
			for (const item of section.items) {
				const event = item.frame?.kind === "event" ? item.frame.event : undefined;
				if (
					event?.kind === "sessionUpdate" &&
					(event.update.sessionUpdate === "user_message" || event.update.sessionUpdate === "user_message_chunk") &&
					typeof event.update.messageId === "string"
				)
					committed.add(event.update.messageId);
			}
		setReceipts((all) => {
			const local = all.filter((receipt) => receipt.botId === botId);
			return all.filter(
				(receipt) => receipt.botId !== botId || !canRetireChatReceipt(receipt, local, (id) => committed.has(id)),
			);
		});
	};
	const observe = async (botId: string, sections: Section[]) => {
		const section = sections.at(-1);
		const frame = section?.items
			.slice()
			.reverse()
			.find((item) => item.kind === "event" && !!item.frame)?.frame;
		let owner: ReturnType<typeof owners>[string];
		if (frame?.kind === "event" && section) {
			try {
				const snapshot = await invoke<AcpConnectionSnapshot>("acp_connection_snapshot", {
					connectionId: frame.connectionId,
				});
				const attachment = snapshot.attachments.find((item) => item.sessionId === section.sessionId);
				if (attachment)
					owner = {
						connectionId: snapshot.connectionId,
						sessionId: section.sessionId,
						attachment,
						capabilities: snapshot.capabilities,
						sections,
					};
			} catch {
				// A later snapshot poll can observe a restarted or rotated bot.
			}
		}
		batch(() => {
			setOwners((all) => ({ ...all, [botId]: owner }));
			observeReceipts(botId, sections);
		});
	};
	const deliver = async (receipt: BotReceipt) => {
		update(receipt.localId, { failed: false, failure: undefined, unconfirmed: false, dispatch: Symbol() });
		timers.set(
			receipt.localId,
			setTimeout(() => update(receipt.localId, { unconfirmed: true }), 30_000),
		);
		try {
			await submit({
				botId: receipt.botId,
				text: receipt.text,
				idempotencyKey: receipt.idempotencyKey,
				...(receipt.steerTurnId ? { steerTurnId: receipt.steerTurnId } : {}),
			});
		} catch (failure) {
			clearTimeout(timers.get(receipt.localId));
			timers.delete(receipt.localId);
			update(receipt.localId, { failed: true, failure: options.failureText(failure) });
		}
		if (options.selected() === receipt.botId) await options.reload();
	};
	const retry = (id: number) => {
		const receipt = local().find((receipt) => receipt.localId === id && receipt.failed);
		// Retrying a refused submission must not cancel the old turn again.
		if (receipt && !options.blocked(receipt.botId)) void deliver({ ...receipt, steerTurnId: undefined });
	};
	const dismiss = (id: number) => {
		clearTimeout(timers.get(id));
		timers.delete(id);
		setReceipts((all) => all.filter((receipt) => receipt.localId !== id || !receipt.unconfirmed));
	};
	/** The receiver `botId` is gone: nothing can deliver its queue any more. */
	const dropQueue = (botId: string) => {
		const lost = receipts().filter((receipt) => receipt.queued && receipt.botId === botId);
		setReceipts((all) => all.filter((receipt) => !lost.includes(receipt)));
		for (const receipt of lost) reportLost(receipt);
	};
	const submissions = createChatQueue<BotReceipt>({
		local,
		all: receipts,
		owner: (receipt) => receipt.botId,
		update,
		remove: (ids) => setReceipts((all) => all.filter((receipt) => !ids.includes(receipt.localId))),
		busy: (receipt) => {
			const state = ownerAttachment(receipt.botId)?.state;
			return state === "prompting" || state === "cancelling";
		},
		blocked: (receipt) => options.blocked(receipt.botId),
		canSteer,
		idle: (receipt) => ownerAttachment(receipt.botId)?.state === "idle",
		deliver: async (receipt, steer) => {
			const sections =
				owners()[receipt.botId]?.sections ?? (receipt.botId === options.selected() ? options.sections() : []);
			const section = sections.at(-1);
			const transcript = createAcpTranscript();
			if (section) for (const item of section.items) if (item.frame) transcript.applyFrame(item.frame);
			const delivery = {
				...receipt,
				correction: steer,
				priorUsers: new Set(
					section
						? transcript
								.entries(section.key)
								.filter((entry) => entry.kind === "user")
								.map(chatUserIdentity)
						: [],
				),
				steerTurnId: steer ? ownerAttachment(receipt.botId)?.activeTurn?.turnId : undefined,
			};
			update(receipt.localId, delivery);
			await deliver(delivery);
		},
	});
	const send = async (text: string, steer = false) => {
		const receipt: BotReceipt = {
			botId: options.selected(),
			localId: ++nextId,
			idempotencyKey: randomUuid(),
			text,
			images: [],
			files: [],
			failed: false,
			correction: steer,
		};
		setReceipts((all) => [...all, receipt]);
		await submissions.submit(receipt, steer);
	};
	/** A command of the ACP session itself, on the connection that the bot uses now.
	 * `refusal` reads the answer of a command that can fail without an error. */
	const onSession = async <T>(
		command: string,
		input?: Record<string, unknown>,
		refusal?: (answer: T) => string | undefined,
	) => {
		const live = owners()[options.selected()];
		if (!live) return;
		try {
			const answer = await invoke<T>(command, {
				connectionId: live.connectionId,
				sessionId: live.sessionId,
				...input,
			});
			await options.reload();
			options.setError(refusal?.(answer) ?? "");
		} catch (failure) {
			options.setError(options.failureText(failure));
		}
	};
	const port = createChatSendPort({
		send,
		steer: (text) => send(text, true),
		queue: submissions.queue,
		busy,
		canSteer,
		blocked: () => options.blocked(options.selected()),
		sendingPrompts: local,
		cancel: () => onSession("acp_session_cancel"),
	});
	return {
		port,
		busy,
		session: () => owners()[options.selected()],
		compact: () => onSession<AcpCompactReceipt>("acp_session_compact", { requestId: randomUuid() }, compactFailure),
		local,
		retry,
		dismiss,
		dropQueue,
		observe,
		queuedBotIds: () => [
			...new Set(
				receipts()
					.filter((receipt) => receipt.queued)
					.map((receipt) => receipt.botId),
			),
		],
	};
}
