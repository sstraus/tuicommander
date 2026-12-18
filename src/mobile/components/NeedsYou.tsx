import { createMemo, createSignal, createUniqueId, For, lazy, onCleanup, onMount, Show, Suspense } from "solid-js";
import { NativeAttentionActions } from "../../components/shared/NativeAttentionActions";
import { OutsideRequestActions } from "../../components/shared/OutsideRequestActions";
import { QuestionTicketActions } from "../../components/shared/QuestionTicketActions";
import { TriggerAttentionActions } from "../../components/shared/TriggerAttentionActions";
import { Button } from "../../components/ui/Button";
import { t } from "../../i18n";
import { inboxStore } from "../../stores/inbox";
import type { InboxEntry, MobileInboxSource } from "../../stores/inboxTypes";
import { storiesUi } from "../../stores/storiesUi";
import styles from "./NeedsYou.module.css";

const StoriesDialog = lazy(() =>
	import("../../components/StoriesDialog/StoriesDialog").then((m) => ({ default: m.StoriesDialog })),
);

export function NeedsYou(props: MobileInboxSource) {
	const [open, setOpen] = createSignal(false);
	const listId = createUniqueId();
	const sections: { id: InboxEntry["section"]; label: () => string }[] = [
		{ id: "answer", label: () => t("inbox.toAnswer", "To answer") },
		{ id: "read", label: () => t("inbox.toRead", "To read") },
		{ id: "activity", label: () => t("inbox.activity", "Activity") },
	];
	onMount(() => onCleanup(inboxStore.retain(props)));

	return (
		<>
			<section class={styles.section} aria-label={t("agentsSection.needsYou", "Needs you")}>
				<Button
					variant="hint"
					geometry="stretch"
					aria-expanded={open()}
					aria-controls={listId}
					onClick={() => setOpen(!open())}
				>
					{t("agentsSection.needsYou", "Needs you")} ({inboxStore.answerCount()})
					<Show when={inboxStore.unreadCount() > 0}>
						<span class={styles.unread}>
							<span class={styles.unreadDot} aria-hidden="true" />
							{t("inbox.unreadCount", "{count} unread", { count: String(inboxStore.unreadCount()) })}
						</span>
					</Show>
					<svg width="12" height="12" viewBox="0 0 12 12" fill="currentColor" aria-hidden="true">
						<path d={open() ? "M1 8 6 3l5 5z" : "M1 4h10L6 9z"} />
					</svg>
				</Button>
				<Show when={open()}>
					<div id={listId} class={styles.list}>
						<Show when={inboxStore.loading()}>
							<p class={styles.message} role="status">
								{t("inbox.loading", "Loading Inbox…")}
							</p>
						</Show>
						<Show when={inboxStore.failed()}>
							<p class={styles.message} role="status">
								{t("inbox.failed", "Some Inbox items could not be loaded.")}
							</p>
						</Show>
						<Show
							when={
								!inboxStore.loading() && !inboxStore.failed() && !inboxStore.unreadCount() && !inboxStore.answerCount()
							}
						>
							<p class={styles.message}>{t("inbox.empty", "Everything is read")}</p>
						</Show>
						<For each={sections}>
							{(section) => {
								const entries = createMemo(
									() =>
										new Map(
											inboxStore
												.entries()
												.filter((entry) => entry.section === section.id)
												.map((entry) => [entry.id, entry]),
										),
								);
								return (
									<Show when={entries().size > 0}>
										<h3 class={styles.heading}>
											{section.label()} ({entries().size})
										</h3>
										<For each={[...entries().keys()]}>
											{(id) => (
												<Show when={entries().get(id)}>
													{(entry) => (
														<div>
															<button
																type="button"
																data-control-layout="row"
																class={styles.item}
																onClick={() => {
																	entry().open(props.onSettings);
																	setOpen(false);
																}}
															>
																<span class={styles.entryHeading}>
																	<Show when={entry().unread}>
																		<span
																			class={styles.unreadDot}
																			role="img"
																			aria-label={t("inbox.unread", "Unread")}
																		/>
																	</Show>
																	<strong>{entry().name}</strong>
																	<span class={styles.detail}>{entry().status}</span>
																</span>
																<span class={styles.detail} title={entry().project}>
																	{entry().project}
																	<Show when={entry().timeMs > 0}>
																		{" · "}
																		<time
																			title={entry().observed ? "First seen" : undefined}
																			dateTime={new Date(entry().timeMs).toISOString()}
																		>
																			{new Date(entry().timeMs).toLocaleTimeString([], {
																				hour: "2-digit",
																				minute: "2-digit",
																			})}
																		</time>
																	</Show>
																</span>
																<span class={styles.preview}>{entry().preview}</span>
															</button>
															<Show when={entry().section === "answer" && entry().waiting}>
																{(item) => (
																	<>
																		<NativeAttentionActions item={item()} source="phone" class={styles.nativeActions} />
																		<TriggerAttentionActions item={item()} class={styles.actions} />
																		<QuestionTicketActions item={item()} class={styles.questionActions} />
																		<Show when={item().kind === "outside_request"}>
																			<OutsideRequestActions item={item()} class={styles.actions} />
																		</Show>
																	</>
																)}
															</Show>
														</div>
													)}
												</Show>
											)}
										</For>
									</Show>
								);
							}}
						</For>
					</div>
				</Show>
			</section>
			<Suspense>
				<Show when={storiesUi.visible() && storiesUi.location()} keyed>
					{(location) => (
						<StoriesDialog
							project={location.project}
							connectionId={location.connectionId}
							onClose={storiesUi.close}
							mobile
						/>
					)}
				</Show>
			</Suspense>
		</>
	);
}
