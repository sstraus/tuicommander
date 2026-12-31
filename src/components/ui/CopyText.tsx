import { createSignal, type JSX, onCleanup, Show, splitProps } from "solid-js";
import { t } from "../../i18n";
import { appLogger } from "../../stores/appLogger";
import { writeClipboard } from "../../utils/clipboard";
import { cx } from "../../utils/cx";
import s from "./CopyText.module.css";

export interface CopyTextProps extends Omit<JSX.ButtonHTMLAttributes<HTMLButtonElement>, "onClick" | "title" | "type"> {
	/** What a click copies; also the visible text when there are no children. */
	text: string;
}

/** Text that a click copies. The confirmation takes the place of the text, so its neighbours stay still. */
export function CopyText(props: CopyTextProps) {
	const [local, rest] = splitProps(props, ["text", "class", "children"]);
	const [copied, setCopied] = createSignal(false);
	let timer: ReturnType<typeof setTimeout> | undefined;
	onCleanup(() => clearTimeout(timer));
	const copy = async () => {
		try {
			await writeClipboard(local.text);
			setCopied(true);
			clearTimeout(timer);
			timer = setTimeout(() => setCopied(false), 1500);
		} catch (error) {
			appLogger.error("app", "Copy failed", error);
		}
	};
	return (
		<button
			{...rest}
			type="button"
			class={cx(s.copyText, local.class)}
			title={`${t("statusBar.clickCopy", "Click to copy:")} ${local.text}`}
			onClick={() => void copy()}
		>
			<span class={cx(s.text, copied() && s.replaced)}>{local.children ?? local.text}</span>
			<Show when={copied()}>
				<span role="status">{t("statusBar.copied", "Copied!")}</span>
			</Show>
		</button>
	);
}
