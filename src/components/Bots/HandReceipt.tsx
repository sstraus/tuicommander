import { type Component, createResource, For, Show } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { t } from "../../i18n";
import { invoke } from "../../invoke";
import { type HandTrail, handTo, type HandReceipt as Receipt } from "../../stores/handTo";
import { toastsStore } from "../../stores/toasts";
import { Button } from "../ui/Button";
import c from "./BotWorkspace.module.css";

const emptyTrail = (): HandTrail => ({ receipts: [], pendingQuestions: 0, firstPendingQuestion: null });
const questionId = (attempt: string, question: string) => `hand-question-${attempt}:${question}`;
const timestamp = (ms: number) => new Date(ms).toLocaleString();

export const HandReceipt: Component<{ receipt: Receipt; revision: object }> = (props) => {
	const [trail, setTrail] = createStore<HandTrail>(emptyTrail());
	let loadedReceipt = "";
	const [request] = createResource(
		() => ({ receipt: props.receipt.reference.id, revision: props.revision }),
		async ({ receipt }) => {
			if (loadedReceipt !== receipt) {
				loadedReceipt = receipt;
				setTrail(emptyTrail());
			}
			const view = await invoke<HandTrail>("bot_hand", { input: { action: "trail", receipt } });
			if (props.receipt.reference.id === receipt) setTrail(reconcile(view));
			return true;
		},
	);
	const markDone = async () => {
		try {
			await invoke("bot_request", { input: { action: "state", id: props.receipt.reference.id, state: "done" } });
			handTo.closeReceipt();
		} catch (error) {
			toastsStore.add(t("bots.handFailure", "Cannot hand work"), String(error), "error");
		}
	};
	let scroller!: HTMLElement;
	let header!: HTMLDivElement;
	const jumpToPending = () => {
		const key = trail.firstPendingQuestion;
		const target = key && document.getElementById(`hand-question-${key}`);
		if (!target || !scroller.contains(target)) return;
		scroller.scrollTo({
			top:
				scroller.scrollTop +
				target.getBoundingClientRect().top -
				scroller.getBoundingClientRect().top -
				header.offsetHeight -
				8,
		});
		target.focus({ preventScroll: true });
	};
	return (
		<section ref={scroller} class={`${c.popover} ${c.receipt}`} aria-label={t("bots.handReceipt", "Hand receipt")}>
			<div ref={header} class={c.receiptHeader}>
				<strong>
					{props.receipt.reference.id} · {props.receipt.state}
				</strong>
				<Show when={trail.pendingQuestions > 0}>
					<Button size="compact" variant="ghost" class={c.pendingCount} onClick={jumpToPending}>
						{t("bots.trail.pendingCount", "{count} pending", { count: String(trail.pendingQuestions) })}
					</Button>
				</Show>
				<Show when={props.receipt.state !== "done"}>
					<Button size="compact" variant="ghost" onClick={() => void markDone()}>
						{t("bots.markDone", "Mark done")}
					</Button>
				</Show>
				<Button size="compact" variant="ghost" onClick={handTo.closeReceipt}>
					{t("bots.closeReceipt", "Close receipt")}
				</Button>
			</div>
			<p>{props.receipt.text}</p>
			<p class={c.receiptMeta}>{props.receipt.sourceObject.target}</p>
			<Show when={props.receipt.sourceObject.error}>{(error) => <p>{error()}</p>}</Show>
			<h3 class={c.trailTitle}>{t("bots.trail.title", "Questions and answers")}</h3>
			<Show when={request.error}>
				<p role="alert">{t("bots.trail.unavailable", "Cannot load the question and answer trail.")}</p>
			</Show>
			<Show when={!request.error && request.loading && trail.receipts.length === 0}>
				<p role="status">{t("bots.trail.loading", "Loading the exchange…")}</p>
			</Show>
			<Show when={!request.error && !request.loading && trail.receipts.length === 0}>
				<p class={c.receiptMeta}>{t("bots.trail.empty", "No questions recorded.")}</p>
			</Show>
			<For each={trail.receipts}>
				{(receipt) => (
					<Show when={receipt.sourceObject.attempt}>
						{(attempt) => (
							<article class={c.attempt}>
								<h4>
									{receipt.reference.id} · {t("bots.trail.attempt", "Attempt")} <code>{attempt().id}</code>
								</h4>
								<For
									each={attempt().questions}
									fallback={<p class={c.receiptMeta}>{t("bots.trail.empty", "No questions recorded.")}</p>}
								>
									{(question) => (
										<div
											id={questionId(attempt().id, question.id)}
											tabIndex={-1}
											class={c.exchange}
											classList={{ [c.unanswered]: !question.answer }}
										>
											<div class={c.question}>
												<div class={c.exchangeMeta}>
													<strong>{t("bots.trail.question", "Question")}</strong>
													<time dateTime={new Date(question.askedMs).toISOString()}>{timestamp(question.askedMs)}</time>
													<Show when={!question.answer}>
														<span class={c.pendingCount}>{t("bots.trail.pending", "Pending")}</span>
													</Show>
												</div>
												<p>{question.text}</p>
												<p class={c.receiptMeta}>
													{t("bots.trail.worker", "Worker")} · {question.asker}
												</p>
												<p class={c.source}>{question.sourceRef}</p>
											</div>
											<Show when={question.answer}>
												{(answer) => (
													<div class={c.answer} classList={{ [c.routedAnswer]: answer().routedToUser }}>
														<div class={c.exchangeMeta}>
															<strong>
																{t("bots.trail.answer", "Answer")} · {answer().answerer}
															</strong>
															<time dateTime={new Date(answer().answeredMs).toISOString()}>
																{timestamp(answer().answeredMs)}
															</time>
														</div>
														<Show when={answer().routedToUser}>
															<p class={c.routedLabel}>{t("bots.trail.routed", "Approval routed to the user")}</p>
														</Show>
														<p>{answer().text}</p>
													</div>
												)}
											</Show>
										</div>
									)}
								</For>
							</article>
						)}
					</Show>
				)}
			</For>
		</section>
	);
};
