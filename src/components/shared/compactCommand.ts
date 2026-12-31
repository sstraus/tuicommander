import { t } from "../../i18n";
import type { AcpAvailableCommand, AcpCapabilitySnapshot, AcpCompactReceipt } from "../../types/acp";
import type { ComposeCommand } from "./composeControlLogic";

/** Whether the backend can compact: by the extension of the agent, or by the `/compact` that the session announces. */
export const offersCompact = (
	capabilities: AcpCapabilitySnapshot | null | undefined,
	commands: readonly AcpAvailableCommand[] | undefined,
): boolean =>
	capabilities?.egoCompactVersion != null ||
	!!commands?.some((command) => command.name === "compact" && (command.type ?? "command") === "command");

/** Why a compaction that the agent answered did not take effect; a `command` turn reports its own result. */
export const compactFailure = (receipt: AcpCompactReceipt): string | undefined =>
	receipt.route === "extension" && receipt.publication.kind === "not_published"
		? t("aiChat.compactNotPublished", "Compaction was not published: {diagnostic}", {
				diagnostic: receipt.publication.diagnostic,
			})
		: undefined;

/** The compact command of a conversation, for AI Chat and bots; undefined when the agent has none. */
export const compactCommand = (chat: {
	capabilities?: () => AcpCapabilitySnapshot | null | undefined;
	availableCommands?: () => readonly AcpAvailableCommand[] | undefined;
	busy: () => boolean;
	compact: () => unknown;
}): ComposeCommand | undefined =>
	offersCompact(chat.capabilities?.(), chat.availableCommands?.())
		? {
				name: "compact",
				description: t("aiChat.compactDescription", "Compact context and continue in the same conversation"),
				unavailable: chat.busy()
					? t("aiChat.compactBusy", "Wait for the current turn to finish before compacting.")
					: undefined,
				run: () => chat.compact(),
			}
		: undefined;
