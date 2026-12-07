import { type Accessor, createSignal, onCleanup } from "solid-js";
import { appLogger } from "../../stores/appLogger";
import { browserChromeDownload, CHROME_DOWNLOAD_STREAM, subscribeEvents } from "./browserClient";

export interface ChromeDownloadState {
	phase: "idle" | "downloading" | "extracting" | "failed";
	received: number;
	total: number;
	message?: string;
}

const IDLE: ChromeDownloadState = { phase: "idle", received: 0, total: 0 };

/** Consented Chrome for Testing download; `onDone` runs once the build is installed. */
export function useChromeDownload(onDone: () => void): {
	state: Accessor<ChromeDownloadState>;
	start: () => void;
} {
	const [state, setState] = createSignal<ChromeDownloadState>(IDLE);
	let stop: (() => void) | undefined;
	const release = () => {
		stop?.();
		stop = undefined;
	};
	onCleanup(release);

	function start() {
		if (stop) return;
		setState({ phase: "downloading", received: 0, total: 0 });
		stop = subscribeEvents(CHROME_DOWNLOAD_STREAM, (ev) => {
			if (ev.type !== "chrome_download") return;
			if (ev.state === "completed") {
				release();
				setState(IDLE);
				onDone();
			} else if (ev.state === "failed") {
				release();
				setState({ phase: "failed", received: 0, total: 0, message: ev.message });
			} else {
				setState({ phase: ev.state, received: ev.received, total: ev.total });
			}
		});
		browserChromeDownload().catch((err) => {
			appLogger.warn("app", "browser: chrome download did not start", err);
			release();
			setState({ phase: "failed", received: 0, total: 0, message: String(err) });
		});
	}

	return { state, start };
}
