/**
 * Format a Unix millisecond timestamp as a short relative string.
 *
 * Options:
 *   showDateFallback — for timestamps older than 24h, return a locale date
 *   string instead of "Nd ago". Useful for note/item timestamps.
 */
export function formatRelativeTime(
	timestamp: number | null | undefined,
	options?: { showDateFallback?: boolean; now?: number },
): string {
	if (!timestamp) return "never";
	const diff = Math.max(0, Math.floor(((options?.now ?? Date.now()) - timestamp) / 1000));
	if (diff < 5) return "just now";
	if (diff < 60) return `${diff}s ago`;
	const diffMin = Math.floor(diff / 60);
	if (diffMin < 60) return `${diffMin}m ago`;
	const diffHr = Math.floor(diffMin / 60);
	if (diffHr < 24) return `${diffHr}h ago`;
	if (options?.showDateFallback) {
		return new Date(timestamp).toLocaleDateString();
	}
	const diffDay = Math.floor(diffHr / 24);
	return `${diffDay}d ago`;
}

/** Compact age without "ago" for tight spaces (e.g. "5s", "3m", "2d"), from elapsed milliseconds. */
export function formatElapsedShort(elapsedMs: number): string {
	if (elapsedMs < 5000) return "just now";
	if (elapsedMs < 60000) return `${Math.floor(elapsedMs / 1000)}s`;
	if (elapsedMs < 3600000) return `${Math.floor(elapsedMs / 60000)}m`;
	if (elapsedMs < 86400000) return `${Math.floor(elapsedMs / 3600000)}h`;
	return `${Math.floor(elapsedMs / 86400000)}d`;
}

/**
 * Compact duration at minute resolution with the two largest non-zero units:
 * "48m", "15h 56m", "1d 1h". Minutes appear only under one day; under one minute is "<1m".
 */
export function formatTimeUntil(ms: number): string {
	const totalMin = Math.floor(Math.max(0, ms) / 60_000);
	if (totalMin < 1) return "<1m";
	if (totalMin < 60) return `${totalMin}m`;
	const totalHours = Math.floor(totalMin / 60);
	const [big, small] =
		totalHours < 24
			? [`${totalHours}h`, totalMin % 60 ? `${totalMin % 60}m` : ""]
			: [`${Math.floor(totalHours / 24)}d`, totalHours % 24 ? `${totalHours % 24}h` : ""];
	return small ? `${big} ${small}` : big;
}

/** Format a duration in milliseconds as a human-readable string (e.g. "2m 5s"). */
export function formatDuration(ms: number): string {
	const totalSec = Math.round(ms / 1000);
	if (totalSec < 60) return `${totalSec}s`;
	const mins = Math.floor(totalSec / 60);
	const secs = totalSec % 60;
	return `${mins}m ${secs}s`;
}

/** Format an ISO timestamp as a relative time string (e.g., "3h ago", "2d ago") */
export function relativeTime(isoString: string): string {
	if (!isoString) return "";

	const now = Date.now();
	const then = new Date(isoString).getTime();
	const diffMs = now - then;
	const diffSec = Math.floor(diffMs / 1000);

	if (diffSec < 60) return "just now";

	const diffMin = Math.floor(diffSec / 60);
	if (diffMin < 60) return `${diffMin}m ago`;

	const diffHour = Math.floor(diffMin / 60);
	if (diffHour < 24) return `${diffHour}h ago`;

	const diffDay = Math.floor(diffHour / 24);
	if (diffDay < 7) return `${diffDay}d ago`;

	if (diffDay < 30) {
		const weeks = Math.floor(diffDay / 7);
		return `${weeks}w ago`;
	}

	const months = Math.floor(diffDay / 30);
	return `${months}mo ago`;
}

/** Short time-of-day string for an ISO timestamp (e.g., "14:32"). */
function timeOfDay(isoString: string): string {
	const d = new Date(isoString);
	return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

/**
 * Relative time with time-of-day suffix for recent commits (< 7 days).
 * E.g., "1d ago · 14:32" or "3w ago" (no time for older).
 */
export function relativeTimeWithClock(isoString: string): string {
	if (!isoString) return "";
	const rel = relativeTime(isoString);
	const diffDay = Math.floor((Date.now() - new Date(isoString).getTime()) / 86_400_000);
	if (diffDay < 7) return `${rel} · ${timeOfDay(isoString)}`;
	return rel;
}

/** Full date+time string for tooltips (e.g., "2026-05-12 14:32:05"). */
export function fullTimestamp(isoString: string): string {
	if (!isoString) return "";
	const d = new Date(isoString);
	const pad = (n: number) => String(n).padStart(2, "0");
	return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
}
