import { createEffect, untrack } from "solid-js";
import type { ChatPromptReceipt } from "./chatReceipts";
import type { ComposeQueue } from "./composeControlLogic";

/** Queued payloads have the same owner and lifetime as delivery receipts. */
export function createChatQueue<T extends ChatPromptReceipt>(options: {
	local: () => T[];
	all: () => T[];
	owner: (receipt: T) => string;
	update: (id: number, patch: Partial<T>) => void;
	remove: (ids: number[]) => void;
	busy: (receipt: T) => boolean;
	blocked: (receipt: T) => boolean;
	canSteer: () => boolean;
	/** Only a verified idle attachment may drain automatically. */
	idle: (receipt: T) => boolean;
	deliver: (receipt: T, steer: boolean) => Promise<void>;
}) {
	const queued = () => options.local().filter((receipt) => receipt.queued);
	const siblings = (receipt: T) => options.all().filter((item) => options.owner(item) === options.owner(receipt));
	const awaitingAdmission = (receipt: T, except?: number) =>
		siblings(receipt).some(
			(receipt) => receipt.localId !== except && !receipt.queued && !receipt.messageId && !receipt.failed,
		);
	const dispatch = async (receipt: T, steer: boolean) => {
		// Claim before any async work, including connection/session restoration.
		options.update(receipt.localId, { queued: false } as Partial<T>);
		try {
			await options.deliver({ ...receipt, queued: false }, steer);
		} catch (failure) {
			options.update(receipt.localId, { unconfirmed: true, failure: String(failure) } as Partial<T>);
		}
	};
	createEffect(() => {
		const owners = new Set<string>();
		for (const head of options.all().filter((receipt) => receipt.queued)) {
			const owner = options.owner(head);
			if (owners.has(owner)) continue;
			owners.add(owner);
			if (!options.idle(head) || options.busy(head) || options.blocked(head) || awaitingAdmission(head)) continue;
			untrack(() => void dispatch(head, false));
		}
	});
	const submit = async (receipt: T, steer = false) => {
		const head = siblings(receipt).find((item) => item.queued && item.localId !== receipt.localId);
		if (!steer && (options.busy(receipt) || awaitingAdmission(receipt, receipt.localId) || head)) {
			options.update(receipt.localId, { queued: true } as Partial<T>);
			// An explicit send can restore an absent attachment without overtaking older input.
			if (
				head &&
				!options.busy(receipt) &&
				!options.idle(receipt) &&
				!options.blocked(receipt) &&
				!awaitingAdmission(receipt)
			)
				await dispatch(head, false);
			return;
		}
		await dispatch(receipt, steer);
	};
	const queue: Omit<ComposeQueue, "send"> = {
		// Chat queues through the main action, not a second Queue button.
		enabled: () => false,
		autoOpen: true,
		count: () => queued().length,
		list: async () =>
			queued().map((receipt) => ({
				id: receipt.localId,
				text: [receipt.text, ...receipt.files.map((file) => file.name), ...receipt.images.map(() => "Image")]
					.filter(Boolean)
					.join("\n"),
				kind: "user_command" as const,
				send_now: "interrupt" as const,
			})),
		clear: () => options.remove(queued().map((receipt) => receipt.localId)),
		remove: (id) =>
			options.remove(
				queued()
					.filter((receipt) => receipt.localId === id)
					.map((receipt) => receipt.localId),
			),
		canSteer: options.canSteer,
		steer: async (id) => {
			const receipt = queued().find((receipt) => receipt.localId === id);
			if (receipt && !options.blocked(receipt) && options.canSteer()) await dispatch(receipt, true);
		},
	};
	return { submit, queue };
}
