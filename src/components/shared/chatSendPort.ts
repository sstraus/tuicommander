import type { Accessor } from "solid-js";
import type { ComposePort, ComposeQueue } from "./composeControlLogic";

interface ChatSendCapabilities {
	busy: Accessor<boolean>;
	canSteer: Accessor<boolean>;
	send: (text: string) => Promise<void>;
	steer: (text: string) => Promise<void>;
	queue: Omit<ComposeQueue, "send">;
	sendingPrompts: Accessor<{ localId: number; failed: boolean }[]>;
	blocked?: Accessor<boolean>;
	notice?: Accessor<string | null>;
	cancel?: () => void | Promise<void>;
}
/** Shared send admission, dispatch ownership and Steer presentation for ACP composers. */
export function createChatSendPort(
	chat: ChatSendCapabilities,
): Pick<ComposePort, "send" | "blocked" | "clearOnDispatch" | "sendLabel" | "notice" | "stop" | "steer" | "queue"> {
	const blocked = () => !!chat.blocked?.();
	const send = async (text: string, steer = false) => {
		if (blocked() || (steer && !chat.canSteer())) return false;
		const before = new Set(chat.sendingPrompts().map((prompt) => prompt.localId));
		await (steer ? chat.steer(text) : chat.send(text));
		return !chat.sendingPrompts().some((prompt) => !before.has(prompt.localId) && prompt.failed);
	};
	return {
		clearOnDispatch: true,
		blocked,
		send,
		sendLabel: () => (chat.busy() ? "Queue" : "Send"),
		queue: { ...chat.queue, send: (text) => send(text) },
		steer: { active: chat.busy, blocked: () => !chat.canSteer(), run: (text) => send(text, true) },
		notice: () =>
			chat.notice?.() ??
			(chat.busy() && !chat.canSteer() ? "Steer is unavailable. Queued messages will wait for the turn to end." : null),
		stop: chat.cancel ? { active: chat.busy, run: chat.cancel } : undefined,
	};
}
