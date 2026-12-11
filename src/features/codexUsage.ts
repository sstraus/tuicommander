/**
 * Codex usage — types.
 *
 * The lifecycle (polling, ticker writes, agent switching) lives in
 * `agentUsage.ts`; this module only owns the Codex-specific shape.
 */

export interface CodexRateWindow {
	used_percent: number;
	limit_window_seconds: number | null;
	/** Seconds until reset — preferred over `reset_at`, it needs no local clock. */
	reset_after_seconds: number | null;
	reset_at: number | null;
}

export interface CodexRateLimit {
	allowed: boolean | null;
	limit_reached: boolean;
	primary_window: CodexRateWindow | null;
	secondary_window: CodexRateWindow | null;
}

export interface CodexAdditionalRateLimit {
	limit_name: string | null;
	metered_feature: string | null;
	rate_limit: CodexRateLimit | null;
}

export interface CodexUsageApiResponse {
	plan_type: string | null;
	rate_limit: CodexRateLimit | null;
	additional_rate_limits: CodexAdditionalRateLimit[];
	credits: { has_credits: boolean; unlimited: boolean; balance: string | null } | null;
	model_usage: Record<string, { available: boolean; available_at: string | null; credits_would_enable: boolean }>;
}

/** Name a window by its length: 18000s -> "5h", 604800s -> "7d".
 * Codex does not label its windows, so the duration is the only honest name. */
export function windowLabel(seconds: number | null): string {
	if (!seconds || seconds <= 0) return "?";
	const hours = Math.round(seconds / 3600);
	if (hours < 24) return `${hours}h`;
	return `${Math.round(hours / 24)}d`;
}
