import type { ComponentProps } from "solid-js";
import { nativeComposerHost } from "./nativeComposerHost";
import { PortablePromptContent } from "./PortablePromptContent";

export type { PromptImageBlock } from "./PortablePromptContent";

export function PromptContent(props: Omit<ComponentProps<typeof PortablePromptContent>, "host">) {
	return <PortablePromptContent {...props} host={nativeComposerHost} />;
}
