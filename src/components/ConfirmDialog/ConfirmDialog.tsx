import { type Component, createEffect, createSignal, type JSX, lazy, onCleanup, Show } from "solid-js";
import { registerModal } from "../../stores/modalStack";
import { cx } from "../../utils/cx";
import { isOnActivatableControl } from "../../utils/enterKey";
import d from "../shared/dialog.module.css";
import { Button } from "../ui/Button";

// Loaded on demand: the archive review pulls the UI and repository stores, which
// would otherwise enter the mobile startup bundle through the shared confirm host.
const ArchiveReview = lazy(() => import("./ArchiveReview").then((m) => ({ default: m.ArchiveReview })));

export interface ConfirmDialogProps {
	visible: boolean;
	title: string;
	message: string;
	confirmLabel?: string;
	confirmDisabled?: boolean;
	children?: JSX.Element;
	/** Adds to the dialog box, for a dialog whose content needs the list width. */
	class?: string;
	cancelLabel?: string;
	/** Optional middle button (e.g. "Don't Save"). Rendered only when set. */
	discardLabel?: string;
	discardDanger?: boolean;
	discardDisabled?: boolean;
	archiveChecklist?: import("../../stores/workspaceIdentity").ArchiveChecklist;
	workspaceName?: string;
	kind?: "warning" | "info" | "error";
	/** Which button Enter activates. Defaults to "confirm"; "none" for a dialog that opens by itself. */
	defaultButton?: "confirm" | "cancel" | "none";
	/** When set, auto-clicks the cancel button after this many ms, showing a countdown on its label. */
	autoCancelMs?: number;
	/** When set, confirms after this many ms, showing a countdown on the confirm label. */
	autoConfirmMs?: number;
	onClose: () => void;
	onConfirm: () => void;
	/** Invoked when the middle discard button is clicked. */
	onDiscard?: () => void;
}

/**
 * In-app confirmation dialog — replaces native Tauri ask() dialogs
 * which render as ugly light-mode macOS system sheets.
 * Uses shared dialog CSS module for consistent dark-theme styling.
 */
export const ConfirmDialog: Component<ConfirmDialogProps> = (props) => {
	let modalRoot: HTMLDivElement | undefined;
	// Countdown until the configured automatic action.
	const [remaining, setRemaining] = createSignal<number | null>(null);
	let countdownTimer: ReturnType<typeof setInterval> | undefined;
	const stopCountdown = () => {
		if (countdownTimer !== undefined) clearInterval(countdownTimer);
		countdownTimer = undefined;
		setRemaining(null);
	};
	const close = () => {
		stopCountdown();
		props.onClose();
	};
	const confirm = () => {
		if (props.confirmDisabled) return;
		stopCountdown();
		props.onConfirm();
	};

	createEffect(() => {
		const duration = props.autoConfirmMs ?? props.autoCancelMs;
		if (!props.visible || !duration || duration <= 0) {
			setRemaining(null);
			return;
		}
		let left = Math.ceil(duration / 1000);
		setRemaining(left);
		countdownTimer = setInterval(() => {
			left -= 1;
			setRemaining(left);
			if (left <= 0) {
				if (props.autoConfirmMs) confirm();
				else close();
			}
		}, 1000);
		onCleanup(stopCountdown);
	});

	createEffect(() => {
		if (!props.visible) return;

		// Escape-to-close is handled centrally (stores/modalStack): registering routes
		// Escape to props.onClose AND stops it reaching the terminal underneath.
		const ignoreEnter = props.defaultButton === "none";
		registerModal(close, () => modalRoot, { ignoreEnter });
		if (ignoreEnter) return;

		const handleKeydown = (e: KeyboardEvent) => {
			if (e.key === "Enter" && !isOnActivatableControl(e)) {
				e.preventDefault();
				// Enter activates the configured default button. Destructive dialogs
				// point it at Cancel so an accidental Enter takes the safe path.
				if ((props.defaultButton ?? "confirm") === "cancel") {
					close();
				} else {
					confirm();
				}
			}
		};

		document.addEventListener("keydown", handleKeydown);
		onCleanup(() => document.removeEventListener("keydown", handleKeydown));
	});

	return (
		<Show when={props.visible}>
			<div class={d.overlay} onClick={close}>
				<div
					ref={modalRoot}
					class={cx(d.popover, props.class)}
					classList={{ [d.checklistPopover]: !!props.archiveChecklist }}
					role="dialog"
					aria-label={props.title}
					onClick={(e) => e.stopPropagation()}
				>
					<div class={d.header}>
						<h4>{props.title}</h4>
					</div>
					<div class={d.body}>
						<Show when={props.archiveChecklist}>
							{(checklist) => (
								<ArchiveReview checklist={checklist()} workspaceName={props.workspaceName} onClose={close} />
							)}
						</Show>
						<Show when={!props.archiveChecklist}>
							<p
								style={{
									margin: 0,
									"white-space": "pre-line",
									"overflow-wrap": "anywhere",
									color: "var(--fg-secondary)",
									"font-size": "var(--font-md)",
								}}
							>
								{props.message}
							</p>
						</Show>
						{props.children}
					</div>
					<div class={d.actions} classList={{ [d.archiveActions]: !!props.archiveChecklist }}>
						<Show when={props.archiveChecklist}>
							<span class={d.archiveHint}>Enter archives · Esc cancels</span>
						</Show>
						<Button class={d.cancelBtn} onClick={close}>
							{props.cancelLabel ?? "Cancel"}
							{props.autoCancelMs && remaining() !== null ? ` (${remaining()})` : ""}
						</Button>
						<Show when={props.discardLabel}>
							<Button
								variant={props.discardDanger ? "danger" : "secondary"}
								disabled={props.discardDisabled}
								title={props.discardDisabled ? props.archiveChecklist?.delete_explanation : undefined}
								onClick={() => {
									if (!props.discardDisabled) props.onDiscard?.();
								}}
							>
								{props.discardLabel}
							</Button>
						</Show>
						<Button variant="primary" class={d.primaryBtn} disabled={props.confirmDisabled} onClick={confirm}>
							{props.confirmLabel ?? "OK"}
							{props.autoConfirmMs && remaining() !== null ? ` (${remaining()})` : ""}
						</Button>
					</div>
				</div>
			</div>
		</Show>
	);
};

export default ConfirmDialog;
