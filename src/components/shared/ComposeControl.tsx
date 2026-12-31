import { nativeComposerHost } from "./nativeComposerHost";
import { PortableComposeControl, type PortableComposeControlProps } from "./PortableComposeControl";

export type ComposeControlProps = Omit<PortableComposeControlProps, "host">;

/** All native chats share the portable editor with the established host services. */
export function ComposeControl(props: ComposeControlProps) {
	return <PortableComposeControl {...props} host={nativeComposerHost} />;
}
