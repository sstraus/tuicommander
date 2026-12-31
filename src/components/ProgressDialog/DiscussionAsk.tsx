import { type Component, createEffect, createSignal, on, Show } from "solid-js";
import { t } from "../../i18n";
import { appLogger } from "../../stores/appLogger";
import { discussionStore } from "../../stores/discussion";
import { toastsStore } from "../../stores/toasts";
import { Button } from "../ui/Button";
import { Textarea } from "../ui/Textarea";
import s from "./Discussion.module.css";

/** Agents with a fork adapter in the backend (`discussion::resolve_target`). */
const FORKABLE_AGENTS = new Set(["claude", "codex", "ego"]);

export interface DiscussionSession {
	sessionId?: string | null;
	agentType?: string | null;
	isRemote?: boolean;
}

/** Why a terminal cannot take a side question, or null when it can. */
function unavailableReason(terminal: DiscussionSession | undefined): string | null {
	if (!terminal) return t("discussion.noTerminal", "The terminal is closed.");
	if (!terminal.agentType || !FORKABLE_AGENTS.has(terminal.agentType))
		return t("discussion.unsupportedAgent", "Side questions support Claude, Codex and ego terminals for now.");
	if (terminal.isRemote) return t("discussion.remote", "Side questions are not available for remote terminals.");
	return null;
}

/** Ask the agent in the selected terminal a side question, answered in a fork. */
export const DiscussionAsk: Component<{ sessionId: string; sessions: readonly DiscussionSession[] }> = (props) => {
	const unavailable = () => unavailableReason(props.sessions.find((session) => session.sessionId === props.sessionId));
	const [question, setQuestion] = createSignal("");
	const [sending, setSending] = createSignal(false);
	let input: HTMLTextAreaElement | undefined;
	createEffect(on(discussionStore.askFocus, () => input?.focus(), { defer: true }));

	const ask = async () => {
		const text = question().trim();
		if (!text || sending()) return;
		setSending(true);
		try {
			await discussionStore.ask(props.sessionId, text);
			setQuestion("");
		} catch (error) {
			const message = error instanceof Error ? error.message : String(error);
			appLogger.warn("discussion", "Side question refused", { error: message });
			toastsStore.add(t("discussion.askFailed", "Cannot ask the side question"), message, "error");
		} finally {
			setSending(false);
		}
	};

	return (
		<Show when={!unavailable()} fallback={<p class={`${s.hint} ${s.askHint}`}>{unavailable()}</p>}>
			<div class={s.ask}>
				<Textarea
					ref={(node) => {
						input = node;
					}}
					autoGrow
					value={question()}
					readOnly={sending()}
					aria-label={t("discussion.placeholder", "Ask about what the agent is doing…")}
					placeholder={t("discussion.placeholder", "Ask about what the agent is doing…")}
					onInput={(event) => setQuestion(event.currentTarget.value)}
					onKeyDown={(event) => {
						if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
							event.preventDefault();
							void ask();
						}
					}}
				/>
				<Button variant="primary" disabled={!question().trim() || sending()} onClick={() => void ask()}>
					{t("discussion.ask", "Ask")}
				</Button>
			</div>
		</Show>
	);
};
