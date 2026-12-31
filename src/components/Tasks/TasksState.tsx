import { Show } from "solid-js";
import { t } from "../../i18n";
import { Button } from "../ui/Button";
import { GatewayNotice } from "../ui/GatewayNotice";
import s from "./TasksState.module.css";

/** A first-load card, or a compact notice above data that remains usable. */
export function TasksState(props: {
	kind: "loading" | "error" | "empty";
	title: string;
	description: string;
	detail?: string | null;
	compact?: boolean;
	cachedAt?: number | null;
	limit?: { until: number } | null;
	onAction?: () => void;
	actionLabel?: string;
	disabled?: boolean;
}) {
	return (
		<div class={props.compact ? s.banner : s.area}>
			<div class={s.card} data-kind={props.kind} role={props.kind === "error" ? "alert" : "status"}>
				<div class={s.message}>
					<h3>
						<svg
							class={props.kind === "loading" ? s.spinner : s.icon}
							viewBox="0 0 16 16"
							width="16"
							height="16"
							fill="currentColor"
							aria-hidden="true"
						>
							<path
								d={
									props.kind === "loading"
										? "M8 1a7 7 0 1 0 7 7h-2a5 5 0 1 1-5-5Z"
										: props.kind === "error"
											? "M8 1 0 15h16L8 1Zm-1 5h2v4H7V6Zm0 5h2v2H7v-2Z"
											: "M2 2h12v12H2V2Zm2 2v8h8V4H4Zm1 2h6v1H5V6Zm0 3h4v1H5V9Z"
								}
							/>
						</svg>
						{props.title}
					</h3>
					<p>{props.description}</p>
					<Show when={props.detail}>
						<p class={s.detail}>{props.detail}</p>
					</Show>
					<GatewayNotice
						limit={props.limit}
						stale={props.kind === "error" && props.compact}
						cachedAt={props.cachedAt}
					/>
				</div>
				<Show when={props.onAction}>
					<Button disabled={props.disabled} onClick={() => props.onAction?.()}>
						{props.actionLabel ?? t("tasks.states.retry", "Retry")}
					</Button>
				</Show>
			</div>
		</div>
	);
}

/** Provider failures replace the first-load result, but never discard loaded rows. */
export function TasksLoadState(props: {
	loading: boolean;
	error: string | null;
	hasData: boolean;
	cachedAt: number | null;
	limit: { until: number } | null;
	onRetry: () => void;
	disabled: boolean;
}) {
	return (
		<>
			<Show when={props.loading}>
				<TasksState
					kind="loading"
					compact={props.hasData}
					title={t("tasks.states.loadingTasks", "Loading tasks…")}
					description={t("tasks.states.loadingDescription", "Waiting for the provider. Your results will appear here.")}
				/>
			</Show>
			<Show when={props.error && !props.loading}>
				<TasksState
					kind="error"
					compact={props.hasData}
					cachedAt={props.cachedAt}
					limit={props.limit}
					title={
						props.hasData
							? t("tasks.states.stale", "Showing previously loaded data")
							: t("tasks.states.tasksFailure", "Tasks could not be loaded")
					}
					description={t(
						"tasks.states.failureDescription",
						"The provider request failed. Retry to request fresh data.",
					)}
					detail={props.error}
					onAction={props.onRetry}
					disabled={props.disabled}
				/>
			</Show>
		</>
	);
}
