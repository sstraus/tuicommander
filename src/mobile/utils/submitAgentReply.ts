import { appLogger } from "../../stores/appLogger";
import { toastsStore } from "../../stores/toasts";
import { HttpRpcError, rpc } from "../../transport";
import { sendCommand } from "../../utils/sendCommand";
import { withAgentRequestDeadline } from "./agentRequest";
import { retryWrite } from "./retryWrite";

interface AgentReply {
	sessionId: string;
	text: string;
	idempotencyKey?: string;
	/** Read the host revision after pending phone transfers have settled. */
	prepareInput?: (signal: AbortSignal) => Promise<number>;
	composerAction?: "reply";
	/** Accepted for a later ready window, not yet delivered to the agent. */
	onQueued?: (sessionId: string) => void;
	/** Read again after a refusal: the wait can end while the request runs. */
	awaitingInput: () => boolean | undefined;
	/** Answer with the option that the refusal names. True when that answered the dialog. */
	answerWithOption?: (refusal: unknown) => Promise<boolean>;
	/** Reveal the native answer controls after the server refused the text. */
	onSelectionRequired?: (sessionId: string) => void;
}

/**
 * Send one reply to a waiting agent. The server refuses it when its Enter would
 * choose an option of an open dialog. Shows the reason and returns false when the
 * reply was not sent.
 */
export async function submitAgentReply(reply: AgentReply): Promise<boolean> {
	const { sessionId, text } = reply;
	try {
		const receipt = await withAgentRequestDeadline(async (signal) => {
			signal.throwIfAborted();
			const expectedRevision = await reply.prepareInput?.(signal);
			return rpc<{
				status: string;
				submitted: boolean;
				acknowledged: boolean;
				reason?: string;
				detail?: string;
			}>(
				"submit_agent_reply",
				{
					sessionId,
					input: text,
					idempotencyKey: reply.idempotencyKey,
					composerAction: reply.composerAction,
					expectedRevision,
				},
				undefined,
				signal,
			);
		});
		if (!receipt.submitted) {
			if (await reply.answerWithOption?.(receipt)) return true;
			if (receipt.reason === "selection_required") reply.onSelectionRequired?.(sessionId);
			toastsStore.add(
				"Reply not sent",
				receipt.detail ?? receipt.reason ?? "The session is not ready for a reply",
				"error",
				true,
			);
			return false;
		}
		if (receipt.status === "queued") {
			reply.onQueued?.(sessionId);
			toastsStore.add("Prompt queued", "Waiting for the next ready window", "info");
			return true;
		}
		if (!receipt.acknowledged) {
			toastsStore.add(
				"Reply sent",
				"The agent did not acknowledge it yet. Check the session before retrying.",
				"warn",
				true,
			);
		}
		return true;
	} catch (err) {
		let msg = err instanceof Error ? err.message : String(err);
		if (err instanceof HttpRpcError) {
			try {
				const result: unknown = JSON.parse(err.body);
				if (await reply.answerWithOption?.(result)) return true;
				const reason = typeof result === "object" && result !== null && "reason" in result ? result.reason : undefined;
				const detail = typeof result === "object" && result !== null && "detail" in result ? result.detail : undefined;
				if (reason === "selection_required") reply.onSelectionRequired?.(sessionId);
				if (typeof detail === "string" && detail.trim()) msg = detail;
				else if (reason === "session_not_found") msg = "This session has ended";
				else if (reason === "agent_not_ready")
					msg = reply.awaitingInput()
						? "The agent is waiting for input. Check its question before retrying."
						: "The agent is busy. Check the session before retrying.";
				else if (reason === "partial_composer")
					msg = "The agent already has a draft. Check the session before retrying.";
				else if (err.status === 409) msg = "The session is not ready. Check it before retrying.";
			} catch {
				/* Keep the server error for a malformed response. */
			}
		}
		toastsStore.add("Reply not sent", msg, "error", true);
		return false;
	}
}

/**
 * Send a ready-made text (a command, an idea or a suggestion) to a session. A waiting agent gets
 * it as a reply, so the server can refuse it. Returns false when it was not sent.
 */
export async function sendSessionText(
	target: Omit<AgentReply, "answerWithOption" | "onSelectionRequired"> & { agentType: string | null | undefined },
): Promise<boolean> {
	const { sessionId, text, agentType } = target;
	if (agentType && target.awaitingInput()) return submitAgentReply(target);
	try {
		// Route through the canonical sendCommand helper: it handles the
		// agent-specific Ctrl-U prefix, the split Enter (Ink raw mode), and
		// bracketed-paste for multi-line input — and skips Ctrl-U on native
		// Windows shells where it would echo literally.
		await sendCommand(
			(data) => retryWrite(() => rpc("write_pty", { sessionId, data, composerText: true })),
			text,
			agentType,
			undefined,
			true,
			sessionId,
		);
		return true;
	} catch (err) {
		const msg = err instanceof HttpRpcError ? err.detail : err instanceof Error ? err.message : String(err);
		appLogger.error("network", `Command send failed after retries: ${msg}`);
		toastsStore.add("Send failed", `Could not send command: ${msg}`, "error", true);
		return false;
	}
}
