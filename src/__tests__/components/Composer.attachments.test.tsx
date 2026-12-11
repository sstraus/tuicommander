import { cleanup, render, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, expect, it, vi } from "vitest";
import { Composer } from "../../components/AIChatPanel/Composer";
import { aiChatDraft } from "../../components/AIChatPanel/draft";
import type { AcpChat } from "../../components/AIChatPanel/useAcpChat";

const upload = vi.hoisted(() => vi.fn());
vi.mock("../../services/uploadAttachment", () => ({ uploadAttachment: upload }));
afterEach(() => {
	cleanup();
	aiChatDraft.reset();
});

// Catches: a non-image upload receipt stages its attachment in the newly selected draft.
it("discards a file receipt that arrives after changing conversations", async () => {
	const [sessionId, setSessionId] = createSignal("original");
	const [shared, setShared] = createSignal<File>();
	const chat = {
		sessionId,
		connectionId: () => "connected",
		phase: () => "live",
		busy: () => false,
		sendingPrompts: () => [],
		configOptions: () => [],
		capabilities: () => null,
		ensureStarted: async () => sessionId(),
	} as unknown as AcpChat;
	const pending = Promise.withResolvers<{ path: string; size: number; notice: string }>();
	upload.mockReturnValue(pending.promise);
	const view = render(() => <Composer chat={chat} sharedFile={shared()} />);
	setShared(new File(["report"], "report.txt", { type: "text/plain" }));
	await waitFor(() => expect(upload).toHaveBeenCalledOnce());
	setSessionId("other");
	pending.resolve({ path: "/original/report.txt", size: 6, notice: "Saved in original" });
	await waitFor(() => expect(view.queryByText("Uploading…")).toBeNull());
	expect(upload).toHaveBeenCalledOnce();
	expect(view.queryByRole("button", { name: "Remove report.txt" })).toBeNull();
	expect(view.queryByText("Saved in original")).toBeNull();
});
