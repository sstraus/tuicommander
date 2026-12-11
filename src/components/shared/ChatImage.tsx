import { type Component, createSignal, createUniqueId, Show } from "solid-js";
import { Portal } from "solid-js/web";
import { t } from "../../i18n";
import { handleOpenUrl } from "../../utils/openUrl";
import { Button } from "../ui/Button";
import s from "./ChatImage.module.css";

type Review = "reviewed" | "changes";

/** Shared by agent reply figures and the images attached to a sent prompt. */
export const ChatImage: Component<{
	src: string | null;
	caption: string;
	source?: string;
	sourceUrl?: string;
	reviewKey?: string;
}> = (props) => {
	const labelId = createUniqueId();
	const [failedSrc, setFailedSrc] = createSignal<string | null>(null);
	const [loadedSrc, setLoadedSrc] = createSignal<string | null>(null);
	const [previewFailed, setPreviewFailed] = createSignal(false);
	const [open, setOpen] = createSignal(false);
	const [outcome, setOutcome] = createSignal<Review | null>(readOutcome());
	const [saveFailed, setSaveFailed] = createSignal(false);
	const available = () => (props.src && props.src !== failedSrc() ? props.src : null);
	let dialog!: HTMLDialogElement;
	let opener: HTMLButtonElement | undefined;

	function readOutcome(): Review | null {
		if (!props.reviewKey) return null;
		try {
			const saved = localStorage.getItem(props.reviewKey);
			return saved === "reviewed" || saved === "changes" ? saved : null;
		} catch {
			return null;
		}
	}
	function record(value: Review) {
		if (!props.reviewKey) return;
		try {
			localStorage.setItem(props.reviewKey, value);
			setOutcome(value);
			setSaveFailed(false);
			dialog.close();
		} catch {
			setSaveFailed(true);
		}
	}
	function inspect(event: MouseEvent & { currentTarget: HTMLButtonElement }) {
		opener = event.currentTarget;
		setPreviewFailed(false);
		setSaveFailed(false);
		setOpen(true);
		dialog.showModal();
	}
	const unavailable = () => (
		<span class={s.unavailable}>
			{t("chatImage.unavailable", "Image unavailable: the original could not be loaded or was not retained.")}
		</span>
	);

	return (
		<figure class={s.figure}>
			<Show when={available()} keyed fallback={unavailable()}>
				{(src) => (
					<button
						type="button"
						data-control-layout="card"
						class={s.thumbnail}
						aria-label={`${t("chatImage.inspect", "Inspect image")}: ${props.caption}`}
						onClick={inspect}
					>
						<img src={src} alt={props.caption} onLoad={() => setLoadedSrc(src)} onError={() => setFailedSrc(src)} />
					</button>
				)}
			</Show>
			<figcaption>
				{props.caption}
				<Show when={props.source}>
					<span class={s.source}>{props.source}</span>
				</Show>
			</figcaption>
			<Show when={available() && loadedSrc() === available() && props.sourceUrl}>
				<Button size="compact" variant="ghost" onClick={() => handleOpenUrl(props.sourceUrl!)}>
					{t("chatImage.openSource", "Open source")}
				</Button>
			</Show>
			<Show when={props.reviewKey}>
				<Button size="compact" onClick={inspect}>
					{t("chatImage.review", "Review screenshot")}
				</Button>
				<span class={s.source} aria-live="polite">
					{outcome() === "reviewed"
						? t("chatImage.reviewed", "Reviewed")
						: outcome() === "changes"
							? t("chatImage.changes", "Needs changes")
							: ""}
				</span>
			</Show>
			<Portal>
				<dialog
					ref={dialog}
					class={s.dialog}
					aria-labelledby={labelId}
					onCancel={(event) => {
						event.preventDefault();
						dialog.close();
					}}
					onClose={() => {
						setOpen(false);
						opener?.focus({ preventScroll: true });
					}}
				>
					<h2 id={labelId}>{props.caption}</h2>
					<Show when={open() && available() && !previewFailed()} fallback={unavailable()}>
						<img class={s.original} src={available()!} alt={props.caption} onError={() => setPreviewFailed(true)} />
					</Show>
					<div class={s.actions}>
						<Button onClick={() => dialog.close()}>{t("chatImage.back", "Back")}</Button>
						<Show when={available() && !previewFailed()}>
							<Button onClick={() => window.open(available()!, "_blank", "noopener,noreferrer")}>
								{t("chatImage.original", "Open original")}
							</Button>
						</Show>
						<Show when={props.reviewKey}>
							<Button
								disabled={!available() || loadedSrc() !== available() || previewFailed()}
								onClick={() => record("reviewed")}
							>
								{t("chatImage.reviewed", "Reviewed")}
							</Button>
							<Button onClick={() => record("changes")}>{t("chatImage.changes", "Needs changes")}</Button>
						</Show>
					</div>
					<Show when={saveFailed()}>
						<p role="alert">{t("chatImage.saveFailed", "The review could not be saved on this device.")}</p>
					</Show>
				</dialog>
			</Portal>
		</figure>
	);
};
