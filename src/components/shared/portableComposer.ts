/** Browser entry point. Native hosts use ComposeControl.tsx for service wiring. */

export type { ComposeDraft, ComposeEditor, ComposePort } from "./composeControlLogic";
export { createComposeControl } from "./composeControlLogic";
export type { ComposeDictation, ComposerHost, ComposeSendTraceEvent } from "./composerHost";
export type { PortableComposeControlProps as ComposeControlProps } from "./PortableComposeControl";
export { PortableComposeControl as ComposeControl } from "./PortableComposeControl";
export { PortableComposeInformation as ComposeInformation } from "./PortableComposeInformation";
export type { PromptImageBlock } from "./PortablePromptContent";
export { PortablePromptContent as PromptContent } from "./PortablePromptContent";
