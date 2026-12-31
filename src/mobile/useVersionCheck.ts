import { createSignal } from "solid-js";
import { appLogger } from "../stores/appLogger";
import { HttpRpcError, readHostVersion } from "../transport";
import { createVisibilityInterval } from "./utils/visibilityInterval";

const CHECK_INTERVAL_MS = 60_000;

/**
 * Polls /api/version to detect when the server has been rebuilt.
 * Returns a signal that becomes true when an update is available,
 * and a function to apply the update (hard reload).
 */
const CONSECUTIVE_FAILURES_THRESHOLD = 2;

export function useVersionCheck() {
	const [updateAvailable, setUpdateAvailable] = createSignal(false);
	const [serverDown, setServerDown] = createSignal(false);
	let consecutiveFailures = 0;

	const clientHash: string = typeof __BUILD_GIT_HASH__ !== "undefined" ? __BUILD_GIT_HASH__ : "";
	const isDev = import.meta.env.DEV;

	async function check() {
		try {
			const { git_hash: serverHash } = await readHostVersion();
			consecutiveFailures = 0;
			setServerDown(false);
			if (!serverHash || !clientHash || isDev) return;
			if (serverHash !== clientHash) {
				appLogger.info("app", `Update available: ${clientHash} → ${serverHash}`);
				setUpdateAvailable(true);
			}
		} catch (error) {
			if (error instanceof HttpRpcError) return;
			consecutiveFailures++;
			if (consecutiveFailures >= CONSECUTIVE_FAILURES_THRESHOLD) {
				setServerDown(true);
			}
		}
	}

	// iOS SW freshness workaround: force SW update check on every page load
	if ("serviceWorker" in navigator) {
		navigator.serviceWorker.ready
			.then((reg) => {
				reg.update().catch(() => {});
			})
			.catch(() => {});
	}

	check();
	createVisibilityInterval(check, CHECK_INTERVAL_MS);

	function applyUpdate() {
		// Cache-bust navigation for iOS standalone mode (location.reload() may serve from RAM cache)
		location.replace(location.pathname + "?v=" + Date.now());
	}

	return { updateAvailable, serverDown, applyUpdate };
}
