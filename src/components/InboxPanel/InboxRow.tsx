import { Show } from "solid-js";
import { inboxStore, waitsForUser } from "../../stores/inbox";
import type { InboxEntry } from "../../stores/inboxTypes";
import { waitingAge } from "../../utils/waitingAge";
import { NativeAttentionActions } from "../shared/NativeAttentionActions";
import { OutsideRequestActions } from "../shared/OutsideRequestActions";
import { QuestionTicketActions } from "../shared/QuestionTicketActions";
import { isDismissible, TriggerAttentionActions } from "../shared/TriggerAttentionActions";
import { Button } from "../ui/Button";
import s from "./InboxPanel.module.css";
import { inboxStatusLabel } from "./labels";

/** The robot head of a bot, also in the Agents tab. */
export const BOT_ICON_PATH =
	"M7 0h2v3h4a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H3a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4V0ZM3 5v8h10V5H3Zm2 2h2v2H5V7Zm4 0h2v2H9V7Zm-4 4h6v1H5v-1Z";

function EntryIcon(props: { bot: boolean; report: boolean }) {
	return (
		<svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
			<path
				d={
					props.bot
						? BOT_ICON_PATH
						: props.report
							? "M3 1h7l3 3v11H3V1Zm1 1v12h8V5H9V2H4Zm1 5h6v1H5V7Zm0 3h6v1H5v-1Z"
							: "M8 1a3 3 0 1 1 0 6 3 3 0 0 1 0-6Zm0 8c4 0 6 2 6 5v1H2v-1c0-3 2-5 6-5Z"
				}
			/>
		</svg>
	);
}

export function InboxRow(props: { onOpenSettings?: (tab: string) => void; entry: InboxEntry; now: number }) {
	const entry = () => props.entry;
	const dismissible = () => {
		const item = waitsForUser(entry()) ? entry().waiting : undefined;
		return item !== undefined && isDismissible(item);
	};
	return (
		<div
			class={s.entry}
			data-section={entry().section}
			data-unread={entry().unread}
			data-status={entry().status}
			data-dismiss-row={dismissible() ? "" : undefined}
		>
			<button type="button" data-control-layout="row" class={s.row} onClick={() => entry().open(props.onOpenSettings)}>
				<span class={s.icon}>
					<EntryIcon bot={entry().bot} report={entry().section === "read"} />
				</span>
				<span class={s.meta}>
					<span class={s.name} title={entry().name}>
						{entry().name}
					</span>
					<span class={s.badge} title={inboxStatusLabel(entry().status)}>
						{inboxStatusLabel(entry().status)}
					</span>
					<span class={s.project} title={entry().project}>
						{entry().project}
					</span>
				</span>
				<span
					class={s.time}
					title={`${entry().observed ? "First seen: " : ""}${new Date(entry().timeMs).toLocaleString()}`}
				>
					{waitingAge(entry().timeMs, props.now)}
				</span>
				<Show when={!waitsForUser(entry()) || entry().waiting?.target?.type !== "question"}>
					<span class={s.preview} title={entry().preview}>
						{entry().preview}
					</span>
				</Show>
			</button>
			<Show when={entry().section === "read"}>
				<div class={s.readToggle}>
					<Button
						shape="icon"
						variant="ghost"
						aria-label={`${entry().unread ? "Mark read" : "Mark unread"}: ${entry().name}`}
						title={entry().unread ? "Mark read" : "Mark unread"}
						onClick={() => inboxStore.setRead(entry().id, entry().unread)}
					>
						<svg width="10" height="10" viewBox="0 0 10 10" fill="currentColor" aria-hidden="true">
							<path
								fill-rule="evenodd"
								d={
									entry().unread
										? "M5 0a5 5 0 1 0 0 10A5 5 0 0 0 5 0Z"
										: "M5 0a5 5 0 1 0 0 10A5 5 0 0 0 5 0Zm0 1a4 4 0 1 1 0 8 4 4 0 0 1 0-8Z"
								}
							/>
						</svg>
					</Button>
				</div>
			</Show>
			<Show when={waitsForUser(entry()) && entry().waiting}>
				{(item) => (
					<>
						<NativeAttentionActions item={item()} class={s.actionGroup} />
						<TriggerAttentionActions item={item()} class={s.actionGroup} />
						<QuestionTicketActions item={item()} class={s.actionGroup} />
						<Show when={item().kind === "outside_request"}>
							<OutsideRequestActions item={item()} class={s.actionGroup} />
						</Show>
					</>
				)}
			</Show>
		</div>
	);
}
