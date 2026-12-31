import { createSignal } from "solid-js";
import { catalogs } from "./catalogs";

const [locale, setLocale] = createSignal("en");

export { locale, setLocale };

/**
 * Locale codes the UI may offer: English, whose text is in the code, and each
 * locale with a catalog. Another code is not offered: it would render the
 * English fallbacks and so lie about being translated.
 */
export const AVAILABLE_LOCALES: string[] = ["en", ...Object.keys(catalogs)].sort();

/**
 * The name of a language written in that language ("Français", not "French"),
 * which is how a speaker finds their own entry in a list. Falls back to the raw
 * code when the runtime cannot name it.
 */
export function localeName(code: string): string {
	try {
		return new Intl.DisplayNames([code], { type: "language" }).of(code) ?? code;
	} catch {
		return code;
	}
}

/**
 * `fallback` is the English text. A key that is composed at run time therefore
 * needs its own literal call for each text, not one generic fallback.
 */
export function t(key: string, fallback: string, params?: Record<string, string>): string {
	// Reading locale() here is what makes every t() call site re-render on a
	// language change.
	const message = catalogs[locale()]?.[key];
	let str = typeof message === "string" ? message : fallback;
	if (params) {
		for (const [k, v] of Object.entries(params)) {
			str = str.replace(new RegExp(`\\{${k}\\}`, "g"), v);
		}
	}
	return str;
}
