import { createSignal } from "solid-js";
import type { AcpHostRequestId, AcpSessionId } from "../types/acp";
import { uiStore } from "./ui";

const [target, setTarget] = createSignal<{ sessionId: AcpSessionId; requestId: AcpHostRequestId }>();

export const aiChatRequestNavigation = {
	target,
	open(sessionId: AcpSessionId, requestId: AcpHostRequestId) {
		setTarget({ sessionId, requestId });
		uiStore.setAiChatPanelVisible(true);
	},
};
