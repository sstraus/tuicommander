import { type Component, createEffect, createSignal, For, Show } from "solid-js";
import { t } from "../../i18n";
import { cycleFocus, deferFocusBehindModal } from "../../stores/modalStack";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import s from "./BrowserTab.module.css";
import type { SelectOption } from "./browserClient";
import type { ChromeDownloadState } from "./useChromeDownload";

const GLOBE =
	"M8 1a7 7 0 1 0 0 14A7 7 0 0 0 8 1zm4.9 6.2h-2.2a11 11 0 0 0-.9-4 5.5 5.5 0 0 1 3.1 4zM8 2.6c.6.8 1.1 2.4 1.2 4.6H6.8C6.9 5 7.4 3.4 8 2.6zM6.2 3.2a11 11 0 0 0-.9 4H3.1a5.5 5.5 0 0 1 3.1-4zM3.1 8.8h2.2c.1 1.5.4 2.9.9 4a5.5 5.5 0 0 1-3.1-4zM8 13.4c-.6-.8-1.1-2.4-1.2-4.6h2.4c-.1 2.2-.6 3.8-1.2 4.6zm1.8-.6c.5-1.1.8-2.5.9-4h2.2a5.5 5.5 0 0 1-3.1 4z";
const ALERT = "M8 1 15 14H1zm-.8 4.5v4h1.6v-4zm0 5.5v1.5h1.6V11z";
const POINTER = "M3 1l10 6-4.5 1L11 13l-2 1-2.5-5L3 12z";

export const Icon: Component<{ path: string; class?: string }> = (props) => (
	<svg class={props.class} width="14" height="14" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
		<path d={props.path} />
	</svg>
);
export { ALERT as ALERT_PATH, GLOBE as GLOBE_PATH, POINTER as POINTER_PATH };

/** Shown when no Chromium-family browser is installed. */
export const NoBrowser: Component<{
	onCheckAgain: () => void;
	onDownload: () => void;
	onInstall: () => void;
	install: ChromeDownloadState;
}> = (props) => {
	const busy = () => props.install.phase === "downloading" || props.install.phase === "extracting";
	const percent = () =>
		props.install.total > 0 ? Math.round((props.install.received / props.install.total) * 100) : undefined;
	return (
		<div class={s.state}>
			<div class={s.box} role="alert">
				<h4>
					<Icon path={GLOBE} />
					{t("browserTab.noBrowser.title", "A Chromium browser is needed")}
				</h4>
				<p>
					{t(
						"browserTab.noBrowser.body",
						"The Browser tab uses an installed Chrome, Edge or Chromium. None was found.",
					)}
				</p>
				<p>
					{t("browserTab.noBrowser.hint", "Install one, or set")} <code>TUIC_DESIGN_CHROME</code>{" "}
					{t("browserTab.noBrowser.hintEnd", "to its executable.")}
				</p>
				<p>
					{t(
						"browserTab.noBrowser.consent",
						"Or let TUICommander download Chrome for Testing from Google's official list. It is used only while no browser is installed.",
					)}
				</p>
				<Show when={busy()}>
					<Show
						when={percent() !== undefined}
						fallback={<progress aria-label={t("browserTab.noBrowser.progress", "Chrome for Testing download")} />}
					>
						<progress
							max={100}
							value={percent()}
							aria-label={t("browserTab.noBrowser.progress", "Chrome for Testing download")}
						/>
					</Show>
					<p>
						{props.install.phase === "extracting"
							? t("browserTab.noBrowser.extracting", "Unpacking…")
							: `${t("browserTab.noBrowser.downloading", "Downloading…")}${percent() === undefined ? "" : ` ${percent()}%`}`}
					</p>
				</Show>
				<Show when={props.install.phase === "failed"}>
					<p role="status">{props.install.message}</p>
				</Show>
				<div class={s.row}>
					<Button onClick={props.onCheckAgain}>{t("browserTab.noBrowser.check", "Check again")}</Button>
					<Button onClick={props.onDownload}>{t("browserTab.noBrowser.download", "Open download page")}</Button>
					<Button variant="primary" disabled={busy()} onClick={props.onInstall}>
						{t("browserTab.noBrowser.install", "Download Chrome for Testing")}
					</Button>
				</div>
			</div>
		</div>
	);
};

/** Page alert / confirm / prompt as a TUIC dialog. It belongs to its tab, which can be hidden or next to
 *  a terminal, so it handles only the keys typed in it and stays out of the window-wide modal stack. */
export const PageDialog: Component<{
	kind: "alert" | "confirm" | "prompt" | "beforeunload";
	origin: string;
	message: string;
	defaultPrompt?: string;
	onReply: (accept: boolean, text?: string) => void;
}> = (props) => {
	let root!: HTMLDivElement;
	const [text, setText] = createSignal(props.defaultPrompt ?? "");
	let okRef: HTMLButtonElement | undefined;
	createEffect(() => {
		if (okRef && !deferFocusBehindModal(okRef)) okRef.focus();
	});
	const submit = () => props.onReply(true, props.kind === "prompt" ? text() : undefined);
	const onKeyDown = (e: KeyboardEvent) => {
		if (e.ctrlKey || e.metaKey || e.altKey) return;
		// Else the window-wide redirect sends a character typed on a button to the terminal.
		e.stopPropagation();
		if (e.key === "Tab") cycleFocus(root, e.shiftKey);
		else if (e.key === "Escape") props.onReply(false);
		else if (e.key === "Enter" && e.target instanceof HTMLInputElement) submit();
		else return;
		e.preventDefault();
	};
	return (
		<div class={s.dialogLayer}>
			{/* Native listener: a delegated one runs on the document, next to the redirect. */}
			<div ref={root} on:keydown={onKeyDown} class={s.box} role="dialog" aria-label={props.origin}>
				<h4>
					<Icon path={ALERT} class={s.attention} />
					{props.origin} {t("browserTab.dialog.says", "says")}
				</h4>
				<p class={s.dialogMessage}>{props.message}</p>
				<Show when={props.kind === "prompt"}>
					<Input value={text()} onInput={(e) => setText(e.currentTarget.value)} aria-label={props.message} />
				</Show>
				<div class={s.row}>
					<Show when={props.kind !== "alert"}>
						<Button onClick={() => props.onReply(false)}>{t("browserTab.dialog.cancel", "Cancel")}</Button>
					</Show>
					<Button variant="primary" ref={okRef} onClick={submit}>
						{t("browserTab.dialog.ok", "OK")}
					</Button>
				</div>
			</div>
		</div>
	);
};

/** TUIC-drawn replacement for the native `<select>` popup, which is not in the screencast. */
export const SelectList: Component<{
	x: number;
	y: number;
	width: number;
	options: SelectOption[];
	onPick: (value: string | null) => void;
}> = (props) => {
	const enabled = () => props.options.filter((o) => !o.disabled);
	const [active, setActive] = createSignal(props.options.find((o) => o.selected)?.value ?? enabled()[0]?.value);
	let ref: HTMLDivElement | undefined;
	createEffect(() => ref?.focus());
	const move = (step: number) => {
		const list = enabled();
		if (!list.length) return;
		const i = list.findIndex((o) => o.value === active());
		setActive(list[(i + step + list.length) % list.length].value);
	};
	const onKeyDown = (e: KeyboardEvent) => {
		const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
		if (step) move(step);
		else if (e.key === "Enter") props.onPick(active() ?? null);
		else if (e.key === "Escape") props.onPick(null);
		else return;
		e.preventDefault();
		e.stopPropagation();
	};
	return (
		<>
			<div class={s.scrim} onMouseDown={() => props.onPick(null)} />
			<div
				ref={ref}
				class={s.selectList}
				role="listbox"
				tabIndex={-1}
				style={{ left: `${props.x}px`, top: `${props.y}px`, "min-width": `${props.width}px` }}
				onKeyDown={onKeyDown}
			>
				<For each={props.options}>
					{(option) => (
						<button
							type="button"
							role="option"
							data-control-layout="row"
							aria-selected={option.selected === true}
							disabled={option.disabled}
							class={s.selectRow}
							classList={{ [s.selectActive]: active() === option.value, [s.selectChecked]: option.selected === true }}
							onMouseEnter={() => setActive(option.value)}
							onClick={() => props.onPick(option.value)}
						>
							{option.selected ? "✓ " : ""}
							{option.label}
						</button>
					)}
				</For>
			</div>
		</>
	);
};

/** Highlight box around the element the agent is acting on, plus its ghost pointer. */
export const AgentOverlay: Component<{
	target?: { x: number; y: number; width: number; height: number; ref?: string };
	pointer?: { x: number; y: number };
}> = (props) => (
	<>
		<Show when={props.target}>
			{(target) => (
				<div
					class={s.agentTarget}
					data-testid="agent-target"
					style={{
						left: `${target().x}px`,
						top: `${target().y}px`,
						width: `${target().width}px`,
						height: `${target().height}px`,
					}}
				>
					<Show when={target().ref}>
						<span class={s.agentTargetLabel}>agent · {target().ref}</span>
					</Show>
				</div>
			)}
		</Show>
		<Show when={props.pointer}>
			{(p) => (
				<span class={s.ghost} data-testid="agent-pointer" style={{ left: `${p().x}px`, top: `${p().y}px` }}>
					<svg width="18" height="18" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
						<path d={POINTER} />
					</svg>
				</span>
			)}
		</Show>
	</>
);
