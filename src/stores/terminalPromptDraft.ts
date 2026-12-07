import { subscribeEvents } from "../transport";
import { appLogger } from "./appLogger";
import { createPromptDraft } from "./promptDraft";

const drafts = new Map<string, ReturnType<typeof createPromptDraft>>();
let listening = false;

/** Release only after the owner's pending edit has reached its persistence boundary. */
export async function closeTerminalPromptDraft(session: string): Promise<void> {
	const owner = drafts.get(session);
	if (!owner) return;
	await owner.flush();
	if (drafts.get(session) === owner) drafts.delete(session);
}

/** Number of retained owners, including owners whose final save is still pending. */
export function terminalPromptDraftOwnerCount(): number {
	return drafts.size;
}

/** Desktop Compose and mobile share the parked draft for the same PTY session. */
export function terminalPromptDraft(session: string) {
	if (!listening) {
		listening = true;
		void subscribeEvents({
			"session-closed": (payload) => {
				const session = (payload as { session_id: string }).session_id;
				void closeTerminalPromptDraft(session);
			},
		}).catch((error) => {
			listening = false;
			appLogger.error("terminal", "Could not subscribe to session closure", error);
		});
	}
	let draft = drafts.get(session);
	if (!draft) {
		draft = createPromptDraft();
		draft.activate(`terminal:${session}`);
		drafts.set(session, draft);
	}
	return draft;
}
