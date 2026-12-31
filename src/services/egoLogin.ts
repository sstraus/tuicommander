/**
 * `ego auth login PROVIDER [--account N] [--renew]`, run by a person in a terminal tab.
 *
 * The login is a browser round trip, a device code or an API key prompt, and
 * every one of them is ego talking to a person over a PTY. TUICommander only
 * opens the tab and types the command: it never sees a key, a code or a token,
 * and it never learns whether the login worked. The provider row says so, in
 * ego's words, once `ego doctor` is asked again.
 */

import { createEffect, createRoot } from "solid-js";
import { t } from "../i18n";
import { settingsStore } from "../stores/settings";
import { terminalsStore } from "../stores/terminals";
import { assignTabToActiveGroup } from "../utils/paneTabAssign";
import { escapeShellArg } from "../utils/shell";

/** Badge for an account whose access ego reports expired (`credential_expired`). */
export function egoAccessExpiredLabel(): string {
	return t("providers.account.expired", "access expired");
}

/** Why an expired ego account needs no immediate action: ego refreshes it, Renew is the fallback. */
export function egoAccessExpiredHint(): string {
	return t("providers.account.expiredHint", "ego refreshes it on its next run; Renew if that fails");
}

/** Which numbered account to sign in, and whether to replace its credential. */
export interface EgoLoginTarget {
	account?: number;
	renew?: boolean;
}

/**
 * The line typed into the tab. Both words that come from outside are quoted;
 * the account number is refused unless it is a positive integer, so nothing
 * but digits reaches the shell unquoted.
 */
export function egoLoginCommand(executable: string, provider: string, target: EgoLoginTarget = {}): string {
	let command = `${escapeShellArg(executable)} auth login ${escapeShellArg(provider)}`;
	if (target.account !== undefined) {
		if (!Number.isSafeInteger(target.account) || target.account < 1) {
			throw new Error(`An ego account number is a positive integer, not ${String(target.account)}.`);
		}
		command += ` --account ${target.account}`;
	}
	if (target.renew) command += " --renew";
	return command;
}

/** Tab title and toast wording for one login. */
export function egoLoginLabel(provider: string, target: EgoLoginTarget = {}): string {
	const account = target.account === undefined ? "" : ` account ${target.account}`;
	return `ego ${target.renew ? "renew" : "login"} ${provider}${account}`;
}

/**
 * Open a focused terminal tab that runs the login, and call `onExit` once when
 * the command has finished (the shell is idle again) or the tab was closed.
 *
 * The shell stays open after ego exits so a refusal ("unknown provider") is
 * still on screen; the person closes the tab. Returns the terminal id.
 */
export function startEgoLogin(provider: string, onExit: () => void, target: EgoLoginTarget = {}): string {
	const executable = settingsStore.state.egoExecutable.trim();
	if (!executable) throw new Error("The ego executable is not configured (Settings → General).");
	const command = egoLoginCommand(executable, provider, target);

	const id = terminalsStore.add({
		sessionId: null,
		fontSize: settingsStore.state.defaultFontSize,
		name: egoLoginLabel(provider, target),
		cwd: null,
		awaitingInput: null,
	});
	terminalsStore.update(id, {
		nameIsCustom: true,
		pendingInitCommand: command,
	});
	assignTabToActiveGroup(id, "terminal");
	terminalsStore.setActive(id);

	createRoot((dispose) => {
		// The shell's first idle is before the command; only busy → not busy is the end.
		let ran = false;
		createEffect(() => {
			const tab = terminalsStore.get(id);
			if (tab?.shellState === "busy") ran = true;
			if (tab && !(ran && tab.shellState !== "busy")) return;
			dispose();
			onExit();
		});
	});
	return id;
}
