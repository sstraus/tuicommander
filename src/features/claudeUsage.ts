/**
 * Claude Usage — types and reset formatting.
 *
 * The lifecycle (polling, ticker writes, switching between agents) lives in
 * `agentUsage.ts`, which drives both Claude and Codex through one ticker slot.
 */

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

interface RateBucket {
	utilization: number;
	resets_at: string | null;
}

/** Spend-based overage bucket. The primary source of usage data for plans
 * (e.g. enterprise) whose accounts don't populate `five_hour`/`seven_day`. */
interface ExtraUsage {
	is_enabled: boolean;
	monthly_limit: number | null;
	used_credits: number | null;
	utilization: number | null;
	resets_at: string | null;
	in_use: boolean;
}

export interface UsageApiResponse {
	five_hour: RateBucket | null;
	seven_day: RateBucket | null;
	seven_day_oauth_apps: RateBucket | null;
	seven_day_opus: RateBucket | null;
	seven_day_sonnet: RateBucket | null;
	seven_day_cowork: RateBucket | null;
	extra_usage: ExtraUsage | null;
	plan: unknown;
	meta: unknown;
	/** Age in seconds of the last known reading served while the endpoint is rate-limited. */
	stale_age_secs?: number | null;
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/** Compact countdown to a reset, e.g. "3d", "5h", "12m".
 * Returns null when there is no date or the reset is in the past.
 * Days use the same floor as the dashboard's formatResetTime so the two agree. */
export function formatResetCompact(isoStr: string | null, now: number = Date.now()): string | null {
	if (!isoStr) return null;
	const diffMs = new Date(isoStr).getTime() - now;
	if (Number.isNaN(diffMs) || diffMs <= 0) return null;
	const diffMin = Math.floor(diffMs / 60_000);
	if (diffMin < 60) return `${diffMin}m`;
	const diffHrs = Math.floor(diffMin / 60);
	if (diffHrs < 24) return `${diffHrs}h`;
	return `${Math.floor(diffHrs / 24)}d`;
}
