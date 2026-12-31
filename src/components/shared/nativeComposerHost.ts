import { convertFileSrc } from "@tauri-apps/api/core";
import { t } from "../../i18n";
import { MobileDictationButton } from "../../mobile/components/MobileDictationButton";
import { createMobileSendTrace } from "../../mobile/components/mobileSendTrace";
import { useBrowserDictation } from "../../mobile/useBrowserDictation";
import { deferFocusBehindModal } from "../../stores/modalStack";
import { createPromptDraft } from "../../stores/promptDraft";
import { isTauri } from "../../transport";
import { getRepoTextColor } from "../../utils/repoColor";
import { browserLocalImageUrl } from "../../utils/repoImageUrl";
import { useComposeImages } from "../ComposePanel/useComposeImages";
import { ChatImage } from "./ChatImage";
import type { ComposerHost } from "./composerHost";

/** The existing desktop and remote hosts keep their established services. */
export const nativeComposerHost: ComposerHost = {
	t,
	createDraft: createPromptDraft,
	useImages: useComposeImages,
	useDictation: useBrowserDictation,
	DictationButton: MobileDictationButton,
	createSendTrace: createMobileSendTrace,
	deferFocus: deferFocusBehindModal,
	repositoryColor: getRepoTextColor,
	imageUrl: (path) => (isTauri() ? convertFileSrc(path) : browserLocalImageUrl(path, true)),
	Image: ChatImage,
};
