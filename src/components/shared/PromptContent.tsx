import { convertFileSrc } from "@tauri-apps/api/core";
import { type Component, createMemo, For, type JSX, Show } from "solid-js";
import { t } from "../../i18n";
import { isTauri } from "../../transport";
import { browserLocalImageUrl } from "../../utils/repoImageUrl";
import { ChatImage } from "./ChatImage";
import s from "./PromptContent.module.css";

/** An ACP image block, inline base64 as the protocol carries it. */
export type PromptImageBlock = { mimeType: string; data: string };

type PromptImage = { src: string | null; title?: string };

/** The same attachment presentation for queued prompts and delivered user messages.
 * Terminal prompts reference images as `[image: path]`; ACP prompts carry image blocks. */
export const PromptContent: Component<{
	text: string;
	images?: readonly PromptImageBlock[];
	prose?: (text: string) => JSX.Element;
}> = (props) => {
	const content = createMemo(() => {
		const images: PromptImage[] = (props.images ?? []).map((block) => ({
			src: `data:${block.mimeType};base64,${block.data}`,
		}));
		const text = props.text.replace(/\[image:\s*([^\]\r\n]+)\]/g, (_, raw: string) => {
			const file = raw.trim();
			images.push({ src: isTauri() ? convertFileSrc(file) : browserLocalImageUrl(file, true), title: file });
			return "";
		});
		return {
			images,
			text: (images.length ? text.trim() : text).replace(/^\[image\]$/gm, () =>
				t("chatImage.unavailable", "Image unavailable: the original could not be loaded or was not retained."),
			),
		};
	});
	return (
		<div class={s.content}>
			<Show when={content().images.length}>
				<div
					class={s.images}
					data-prompt-images={
						content().images.length === 1 ? "single" : content().images.length === 2 ? "pair" : "grid"
					}
				>
					<For each={content().images}>
						{(image) => (
							<ChatImage src={image.src} caption={image.title ?? t("chatImage.attached", "Attached image")} />
						)}
					</For>
				</div>
			</Show>
			<Show when={content().text}>
				<div class={s.prose}>{props.prose ? props.prose(content().text) : content().text}</div>
			</Show>
		</div>
	);
};
