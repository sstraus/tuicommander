import { type Component, For, onCleanup, Show } from "solid-js";
import { type Toast, toastsStore } from "../../stores/toasts";
import { onClickKeyDown } from "../../utils/a11y";
import { ProgressReply } from "../ProgressDialog/ProgressReply";
// Mobile shares this list; the UI barrel eagerly loads desktop renderers and stores.
import { Button } from "../ui/Button";
import styles from "./ToastContainer.module.css";

/** "Go to repo": `onClick` returns false when it could not navigate, and the toast stays. */
export type RepoAction = { label: string; onClick: () => boolean };
type ToastAction = RepoAction | NonNullable<Toast["action"]>;

interface ToastListProps {
	onDismiss: (toast: Toast) => void;
	repoName: (toast: Toast) => string | null;
	repoAction?: (toast: Toast) => RepoAction | null;
	/** Px to keep clear on the right, e.g. for a docked panel. */
	rightInset?: number;
}

const ProgressToastReply: Component<{ toast: Toast; part: "controls" | "composer" }> = (props) => {
	let release: (() => void) | undefined;
	const activeChanged = (active: boolean) => {
		if (active && !release) release = toastsStore.retain(props.toast.id);
		else if (!active) {
			release?.();
			release = undefined;
		}
	};
	onCleanup(() => release?.());
	return (
		<Show when={props.toast.progress}>
			{(entry) => (
				<ProgressReply
					entry={entry()}
					part={props.part}
					onActiveChange={props.part === "controls" ? activeChanged : undefined}
				/>
			)}
		</Show>
	);
};

/** Shared toast presentation. Navigation stays in the shell-specific wrapper. */
export const ToastList: Component<ToastListProps> = (props) => {
	function toastActions(toast: Toast): ToastAction[] {
		const repoAction = props.repoAction?.(toast);
		return [
			...(repoAction ? [repoAction] : []),
			...(toast.secondaryAction ? [toast.secondaryAction] : []),
			...(toast.action && (toast.action.available?.() ?? true) ? [toast.action] : []),
		];
	}

	return (
		<Show when={toastsStore.toasts.length > 0}>
			<div
				class={styles.container}
				style={props.rightInset ? { "--toast-right-inset": `${props.rightInset}px` } : undefined}
			>
				<For each={toastsStore.toasts}>
					{(toast) => (
						<div
							class={styles.toast}
							data-level={toast.level}
							role="button"
							tabIndex={0}
							onClick={() => props.onDismiss(toast)}
							onKeyDown={onClickKeyDown(() => props.onDismiss(toast))}
						>
							<span class={styles.level} data-level={toast.level} />
							<span class={styles.body}>
								<span class={styles.titleRow}>
									<Show when={props.repoName(toast)}>{(name) => <span class={styles.repo}>{name()}</span>}</Show>
									<span class={styles.title}>
										{toast.title}
										<Show when={(toast.count ?? 1) > 1}> ×{toast.count}</Show>
									</span>
								</span>
								{toast.message && <span class={styles.message}>{toast.message}</span>}
							</span>
							<span class={styles.actions}>
								<ProgressToastReply toast={toast} part="controls" />
								<For each={toastActions(toast)}>
									{(action) => (
										<Button
											size={toast.progress ? "compact" : undefined}
											variant={action === toast.action ? "primary" : "secondary"}
											onClick={(event) => {
												event.stopPropagation();
												// A toast's own action always dismisses it; only the repo action reports failure.
												const navigated = action.onClick();
												if (action === toast.action || navigated !== false) toastsStore.remove(toast.id);
											}}
										>
											{action.label}
										</Button>
									)}
								</For>
							</span>
							<ProgressToastReply toast={toast} part="composer" />
						</div>
					)}
				</For>
			</div>
		</Show>
	);
};
