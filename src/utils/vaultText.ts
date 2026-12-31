/** Text of saved keys, shared by Settings and the private window. The private
 * window loads no store, so this module imports nothing. */

const CLOCK: Intl.DateTimeFormatOptions = { hour: "2-digit", minute: "2-digit", hour12: false };

export function dayLabel(ms: number): string {
	return new Date(ms).toLocaleDateString("en-GB", { day: "numeric", month: "short" });
}

/** The register of uses keeps 90 days, so an older key without a use may have one. */
const REGISTER_MS = 90 * 86_400_000;

/** "Today, 09:12", "Yesterday, 18:40", "22 Dec, 02:00" or "Never". */
export function lastUseLabel(ms: number | null, since: number, now = new Date()): string {
	if (ms === null) return now.getTime() - since > REGISTER_MS ? "Not in 90 days" : "Never";
	const used = new Date(ms);
	const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1);
	const day =
		used.toDateString() === now.toDateString()
			? "Today"
			: used.toDateString() === yesterday.toDateString()
				? "Yesterday"
				: dayLabel(ms);
	return `${day}, ${used.toLocaleTimeString("en-GB", CLOCK)}`;
}

/** One line for an exact argv. An argument that a space, quote or invisible
 * character could disguise is quoted, with that character spelled out. */
export function commandText(argv: string[]): string {
	return argv
		.map((arg) =>
			/^[\w@%+=:,./-]+$/.test(arg)
				? arg
				: JSON.stringify(arg).replace(
						/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/gu,
						(char) => `\\u{${char.codePointAt(0)?.toString(16)}}`,
					),
		)
		.join(" ");
}
