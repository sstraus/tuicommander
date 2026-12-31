import { createSignal, For, Show } from "solid-js";
import { t } from "../../i18n";
import { invoke } from "../../invoke";
import { appLogger } from "../../stores/appLogger";
import { type QuestionTicket, type WaitingItem, waitingItemsStore } from "../../stores/waitingItems";
import { cx } from "../../utils/cx";
import { Button } from "../ui/Button";
import { Textarea } from "../ui/Textarea";
import s from "./QuestionTicketActions.module.css";

/** A normal mail reply, not an ACP permission or a gate on the bot's work. */
export function QuestionTicketActions(props: {
	item: WaitingItem;
	class?: string;
	/** The row above shows the question, **Write** opens the answer field, and buttons have the form size. */
	inSheet?: boolean;
}) {
	const ticket = () => (props.item.target?.type === "question" ? props.item.target.ticket : undefined);
	const [draft, setDraft] = createSignal("");
	const [writing, setWriting] = createSignal(false);
	const [pending, setPending] = createSignal(false);
	const [error, setError] = createSignal("");
	async function answer(label?: string) {
		const source = ticket();
		if (!source || pending()) return;
		setPending(true);
		setError("");
		try {
			await invoke<QuestionTicket>("bot_question", {
				input: { action: "answer", id: source.id, answer: source.answer ?? label ?? draft() },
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
				<div class={cx(s.root, props.class)}>
					<Show when={!props.inSheet}>
						<p class={s.question}>{source().question}</p>
					</Show>
					<Show when={source().answer}>
						<p>
							{t("bots.answer", "Answer")}: {source().answer}
						</p>
					</Show>
					<Show when={!source().delivered}>
						<Show when={!source().answer}>
							<Show when={source().options?.length || props.inSheet}>
								<div class={s.options}>
									<For each={source().options}>
										{(label) => (
											<Button
												size={props.inSheet ? "default" : "compact"}
												wrap
												disabled={pending()}
												onClick={() => void answer(label)}
											>
												{label}
											</Button>
										)}
									</For>
									<Show when={props.inSheet}>
										<Button
											size={props.inSheet ? "default" : "compact"}
											variant="ghost"
											aria-expanded={writing()}
											disabled={pending()}
											onClick={() => setWriting((open) => !open)}
										>
											{t("bots.writeAnswer", "Write")}
										</Button>
									</Show>
								</div>
							</Show>
							<Show when={!props.inSheet || writing()}>
								<Textarea
									aria-label={t("bots.answer", "Answer")}
									rows="3"
									value={draft()}
									readOnly={pending()}
									onInput={(event) => setDraft(event.currentTarget.value)}
								/>
							</Show>
						</Show>
						<Show when={!props.inSheet || writing() || source().answer}>
							<Button
								size={props.inSheet ? "default" : "compact"}
								disabled={pending() || !(source().answer ?? draft()).trim()}
								onClick={() => void answer()}
							>
								{source().answer ? t("bots.retryAnswer", "Retry mail delivery") : t("bots.sendAnswer", "Send answer")}
							</Button>
						</Show>
					</Show>
					<Show when={source().delivered}>
						<span>{t("bots.answered", "Answered")}</span>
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
				<For each={props.items}>
					{(item) => (
						<div>
							<strong>{item.title}</strong>
							<QuestionTicketActions item={item} />
						</div>
					)}
				</For>
			</section>
		</Show>
	);
}
