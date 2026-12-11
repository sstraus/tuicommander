/** Provider-retry status from ego's `it.straus.ego/providerRetry` session-info patch. */
export interface AcpProviderRetry {
	text: string;
	canForce?: boolean;
	/** Structured wait; the countdown renders from these, never from `text`. */
	attempt?: number;
	/** Finite plans only: `attempt` is a bare counter in recovery. */
	limit?: number;
	cause?: string;
	capacity?: boolean;
	/** Presentation deadline measured when the update arrived, never from panel mount. */
	retryAt?: number;
}

export interface RawProviderRetry {
	text?: unknown;
	attempt?: unknown;
	limit?: unknown;
	cause?: unknown;
	capacity?: unknown;
	phase?: unknown;
	delayMs?: unknown;
	state?: unknown;
	force?: { version?: unknown; method?: unknown };
}

export function parseProviderRetry(raw: RawProviderRetry, text: string): AcpProviderRetry {
	const { delayMs, force, attempt, limit, cause } = raw;
	return {
		// Older ego versions appended an RPC hint to the display string.
		text: text.replace(/, recovery horizon \d+s; retry now: _it\.straus\.ego\/retry(?=\)$)/, ""),
		...(raw.state === "waiting" && force?.version === 1 && force.method === "_it.straus.ego/retry"
			? { canForce: true }
			: {}),
		...(typeof delayMs === "number" && Number.isFinite(delayMs) && delayMs >= 0
			? { retryAt: Date.now() + delayMs }
			: {}),
		...(typeof attempt === "number" ? { attempt } : {}),
		...(typeof limit === "number" && raw.phase !== "recovery" ? { limit } : {}),
		...(typeof cause === "string" ? { cause } : {}),
		...(raw.capacity === true ? { capacity: true } : {}),
	};
}
