import { createSignal, For, Show } from "solid-js";
import { t } from "../../i18n";
import { invoke } from "../../invoke";
import { appLogger } from "../../stores/appLogger";
import { type QuestionTicket, type WaitingItem, waitingItemsStore } from "../../stores/waitingItems";
import { Button } from "../ui/Button";
import { Textarea } from "../ui/Textarea";

/** A normal mail reply, not an ACP permission or a gate on the bot's work. */
export function QuestionTicketActions(props: { item: WaitingItem; class?: string }) {
	const ticket = () => (props.item.target?.type === "question" ? props.item.target.ticket : undefined);
	const [draft, setDraft] = createSignal("");
	const [pending, setPending] = createSignal(false);
	const [error, setError] = createSignal("");
	async function answer() {
		const source = ticket();
		if (!source || pending()) return;
		setPending(true);
		setError("");
		try {
			await invoke<QuestionTicket>("bot_question", {
				input: { action: "answer", id: source.id, answer: source.answer ?? draft() },
			});
			await waitingItemsStore.refresh();
		} catch (cause) {
			setError(String(cause));
			appLogger.error("app", "Cannot answer bot question", cause);
		} finally {
			setPending(false);
		}
	}
	return (
		<Show when={ticket()}>
			{(source) => (
				<div class={props.class}>
					<p>
						{t("bots.nonBlockingQuestion", "Non-blocking question")} · {source().sessionId}
					</p>
					<Show when={source().answer}>
						<p>
							{t("bots.answer", "Answer")}: {source().answer}
						</p>
					</Show>
					<Show when={!source().delivered}>
						<Show when={!source().answer}>
							<Textarea
								aria-label={t("bots.answer", "Answer")}
								rows="3"
								value={draft()}
								onInput={(event) => setDraft(event.currentTarget.value)}
							/>
						</Show>
						<Button
							size="compact"
							disabled={pending() || !(source().answer ?? draft()).trim()}
							onClick={() => void answer()}
						>
							{source().answer ? t("bots.retryAnswer", "Retry mail delivery") : t("bots.sendAnswer", "Send answer")}
						</Button>
					</Show>
					<Show when={source().delivered}>
						<span>{t("bots.answered", "Answered by normal mail")}</span>
					</Show>
					<Show when={error()}>
						<p role="alert">{error()}</p>
					</Show>
				</div>
			)}
		</Show>
	);
}

export function ResolvedBotQuestions(props: { items: WaitingItem[]; class?: string }) {
	return (
		<Show when={props.items.length > 0}>
			<section class={props.class} aria-label={t("bots.answeredQuestions", "Answered questions")}>
				<h4>{t("bots.answeredQuestions", "Answered questions")}</h4>
				<For each={props.items}>
					{(item) => (
						<div>
							<strong>{item.title}</strong>
							<p>{item.detail}</p>
							<QuestionTicketActions item={item} />
						</div>
					)}
				</For>
			</section>
		</Show>
	);
}
