import type { ClientPlatform } from "./clientPlatform";

/** The page as host: the desktop webview, a browser and the phone web app. */
export const browserPlatform: ClientPlatform = {
	baseUrl() {
		if (typeof window === "undefined") return "";
		// React Native has `window` but no `location`. An empty address there would
		// turn every request into a relative URL that fails far from the cause.
		if (!window.location) throw new Error("No page address: call setClientPlatform before loading shared modules");
		return window.location.origin ?? "";
	},
	openEvents: (url) => new EventSource(url),
	storage: {
		getItem: (key) => localStorage.getItem(key),
		setItem: (key, value) => localStorage.setItem(key, value),
	},
	onStorageChange(key, changed) {
		if (typeof window === "undefined") return;
		window.addEventListener("storage", (event) => {
			if (event.key === key) changed();
		});
	},
};
