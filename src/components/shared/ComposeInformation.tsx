import type { ComponentProps } from "solid-js";
import { nativeComposerHost } from "./nativeComposerHost";
import { PortableComposeInformation } from "./PortableComposeInformation";

export function ComposeInformation(props: Omit<ComponentProps<typeof PortableComposeInformation>, "host">) {
	return <PortableComposeInformation {...props} host={nativeComposerHost} />;
}
