const SCHEME = /^[a-z][a-z0-9+.-]*:/i;
const LOCAL = /^(localhost|\d{1,3}(\.\d{1,3}){3}|\[[0-9a-f:]+\])(:\d+)?([/?#]|$)/i;

/** Turn address-bar text into a URL: keep schemes, default hosts to https (local ones to http), else search. */
export function normalizeAddress(input: string): string {
	const text = input.trim();
	if (!text) return "";
	if (SCHEME.test(text) && !/^[^/]*:\d+([/?#]|$)/.test(text)) return text;
	if (LOCAL.test(text)) return `http://${text}`;
	if (!/\s/.test(text) && /^[^/?#]*\.[^/?#]+/.test(text)) return `https://${text}`;
	return `https://duckduckgo.com/?q=${encodeURIComponent(text)}`;
}

const HOST = /^[a-z0-9-]+(\.[a-z0-9-]+)*\.[a-z]{2,}(:\d+)?([/?#]|$)/i;

/**
 * The text as a page address, or null when it reads as anything else. Stricter
 * than `normalizeAddress`: the command palette must not take a command for a site.
 */
export function addressOf(input: string): string | null {
	const text = input.trim();
	if (!text || /\s/.test(text)) return null;
	if (/^https?:\/\/[^/?#]+/i.test(text)) return text;
	if (LOCAL.test(text)) return `http://${text}`;
	if (HOST.test(text)) return `https://${text}`;
	return null;
}

/** The host of a URL, "" when it has none (about:blank, malformed). */
export function hostOf(url: string): string {
	try {
		return new URL(url).host;
	} catch {
		return "";
	}
}
