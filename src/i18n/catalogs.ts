/**
 * Message catalogs by locale code. To add a language, add its catalog here.
 *
 * English has none: its text is the fallback of each `t()` call, and a shipped
 * copy would repeat every text in the start bundle. `en.json` stays the source
 * for translators; `i18nKeyCollisions.test.ts` holds it equal to the call sites.
 */
export const catalogs: Record<string, Record<string, string>> = {};
