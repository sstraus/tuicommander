import { convertFileSrc } from "@tauri-apps/api/core";
import { type Component, createMemo, createSignal, For, type JSX, Show } from "solid-js";
import { isTauri } from "../../transport";
import { browserLocalImageUrl } from "../../utils/repoImageUrl";
import s from "./PromptContent.module.css";

/** An ACP image block, inline base64 as the protocol carries it. */
export type PromptImageBlock = { mimeType: string; data: string };

type PromptImage = { src: string | null; title?: string };

const ImagePreview: Component<{ image: PromptImage }> = (props) => {
	const [failed, setFailed] = createSignal(false);
	return (
		<div class={s.frame} title={props.image.title}>
			<Show
				when={props.image.src && !failed()}
				fallback={
					<span class={s.unavailable} role="img" aria-label="Image unavailable">
						Image unavailable
					</span>
				}
			>
				<img src={props.image.src!} alt="Attached image" onError={() => setFailed(true)} />
			</Show>
		</div>
	);
};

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
		return { images, text: images.length ? text.trim() : text };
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
					<For each={content().images}>{(image) => <ImagePreview image={image} />}</For>
				</div>
			</Show>
			<Show when={content().text}>
				<div class={s.prose}>{props.prose ? props.prose(content().text) : content().text}</div>
			</Show>
		</div>
	);
};
